import type { CalendarEvent, CalendarInfo, CalendarTokens } from './types.js';
import type { OAuthClientCredentials } from '../email/oauth.js';

const authority = 'https://login.microsoftonline.com/common/oauth2/v2.0';
const scope = 'offline_access User.Read Calendars.Read';
const graph = 'https://graph.microsoft.com/v1.0/me';
export const teamsCalendar: CalendarInfo = {
  id: 'primary', name: 'Microsoft Teams', description: '', timeZone: 'UTC',
  primary: true, selected: true, accessRole: 'reader',
};

export function authorizeMicrosoft(clientId: string, redirectUri: string, state: string, challenge: string) {
  const params = new URLSearchParams({ client_id: clientId, redirect_uri: redirectUri, state,
    response_type: 'code', scope, code_challenge_method: 'S256', code_challenge: challenge });
  return `${authority}/authorize?${params}`;
}

export async function microsoftTokens(credentials: OAuthClientCredentials,
  grant: { code: string; redirect_uri: string; code_verifier: string } | { refresh_token: string },
): Promise<CalendarTokens> {
  const refresh = 'refresh_token' in grant;
  const response = await fetch(`${authority}/token`, {
    method: 'POST', redirect: 'error', signal: AbortSignal.timeout(15000),
    body: new URLSearchParams({ client_id: credentials.clientId, client_secret: credentials.clientSecret,
      scope, grant_type: refresh ? 'refresh_token' : 'authorization_code', ...grant }),
  });
  if (!response.ok) throw new Error('Microsoft calendar authorization failed. Sign in again in Messenger.');
  const data = await response.json() as { access_token?: string; refresh_token?: string; expires_in: number };
  const refreshToken = data.refresh_token || (refresh ? grant.refresh_token : null);
  if (!data.access_token || !refreshToken) throw new Error('Microsoft did not grant ongoing calendar access.');
  return { accessToken: data.access_token, refreshToken, expiresAt: Date.now() + data.expires_in * 1000 };
}

async function graphGet<T>(url: string, token: string): Promise<T> {
  if (!url.startsWith(`${graph}/`) && !url.startsWith(`${graph}?`)) throw new Error('Invalid calendar page.');
  const response = await fetch(url, { headers: { Authorization: `Bearer ${token}`, Prefer: 'outlook.timezone="UTC"' },
    redirect: 'error', signal: AbortSignal.timeout(15000) });
  if (!response.ok) throw new Error(`Microsoft calendar request failed (${response.status}).`);
  return await response.json() as T;
}

export async function microsoftEmail(token: string) {
  const profile = await graphGet<{ mail?: string; userPrincipalName?: string }>(`${graph}?$select=mail,userPrincipalName`, token);
  const email = (profile.mail || profile.userPrincipalName)?.trim().toLowerCase();
  if (!email) throw new Error('Missing Microsoft account email.');
  await graphGet(`${graph}/calendar?$select=id`, token);
  return email;
}

type Person = { emailAddress?: { name?: string; address?: string } };
type Event = {
  id: string; subject?: string; bodyPreview?: string; location?: { displayName?: string };
  start: { dateTime: string }; end: { dateTime: string }; isAllDay: boolean; isCancelled?: boolean;
  organizer?: Person; attendees?: Person[]; webLink?: string;
};
function identity(person?: Person) {
  return person?.emailAddress?.name || person?.emailAddress?.address || '';
}
function date(value: string, allDay: boolean) {
  if (allDay) return value.slice(0, 10);
  return new Date(/Z|[+-]\d\d:\d\d$/.test(value) ? value : `${value}Z`).toISOString();
}

export async function microsoftEvents(token: string, startDateTime: string, endDateTime: string, limit: number, query?: string) {
  const params = new URLSearchParams({ startDateTime, endDateTime, $orderby: 'start/dateTime', $top: '250',
    $select: 'id,subject,bodyPreview,location,start,end,isAllDay,isCancelled,organizer,attendees,webLink' });
  let url: string | undefined = `${graph}/calendarView?${params}`;
  const events: CalendarEvent[] = [];
  const search = query?.trim().toLowerCase();
  for (let page = 0; url && page < 20; page++) {
    const data: { value: Event[]; '@odata.nextLink'?: string } = await graphGet(url, token);
    for (const item of data.value) {
      if (item.isCancelled) continue;
      const title = item.subject || '(No title)';
      const description = item.bodyPreview || '';
      const location = item.location?.displayName || '';
      if (search && !`${title} ${description} ${location}`.toLowerCase().includes(search)) continue;
      events.push({ id: item.id, calendarId: teamsCalendar.id, calendarName: teamsCalendar.name,
        title, description, location, start: date(item.start.dateTime, item.isAllDay), end: date(item.end.dateTime, item.isAllDay),
        allDay: item.isAllDay, status: 'confirmed', organizer: identity(item.organizer),
        attendees: (item.attendees ?? []).map(identity), htmlLink: item.webLink });
      if (events.length >= limit) return events;
    }
    url = data['@odata.nextLink'];
  }
  return events;
}
