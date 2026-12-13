import { assertEmailBodyFormatting, emailBodyGuidance, plainEmailBodyGuidance } from '../../../packages/gateway/src/tools/email-body-format.ts';

export function dispatch(call: { op: string; cases: Array<{ body?: string; html: boolean }> }) {
  if (call.op !== 'emailbody.format') throw new Error('unknown email body operation');
  return {
    plainEmailBodyGuidance,
    emailBodyGuidance,
    errors: call.cases.map(({ body, html }) => {
      try {
        assertEmailBodyFormatting(body, html);
        return null;
      } catch (error) {
        return error instanceof Error ? error.message : String(error);
      }
    }),
  };
}
