import { describe, expect, it } from 'vitest'
import { deliveryAdvances, messengerDeliveryState, messengerAttachmentNotificationText, isStatusRoom, messengerConnectionLink, messengerNotificationPreview } from './messenger.js'

describe('messenger helpers', () => {
  it('omits the username when creating a connection link', () => {
    const url = new URL(messengerConnectionLink('https://matrix.example'), 'https://jait.example')
    expect(url.searchParams.get('homeserver')).toBe('https://matrix.example')
    expect(url.searchParams.has('username')).toBe(false)
  })

  it('recognizes a status room from its topic without a name', () => {
    expect(isStatusRoom({ topic: 'Status updates from your contacts' })).toBe(true)
    expect(isStatusRoom({})).toBe(false)
  })
})

it('bounds notification previews without an ellipsis and keeps emoji intact', () => {
  expect(messengerNotificationPreview(' hello\n world ')).toBe('hello world')
  expect(messengerNotificationPreview('😀😀😀😀', 3)).toBe('😀😀😀')
  expect(messengerNotificationPreview('abc', 3)).toBe('abc')
  expect(messengerNotificationPreview('a'.repeat(300))).toBe('a'.repeat(300))
  expect(messengerNotificationPreview('a'.repeat(600))).toBe('a'.repeat(500))
})

it('keeps delivery progress monotonic and prioritizes failure over stale receipts', () => {
  expect(deliveryAdvances(undefined, 'sending')).toBe(true)
  expect(deliveryAdvances('sent', 'received')).toBe(true)
  expect(deliveryAdvances('read', 'received')).toBe(false)
  expect(deliveryAdvances('sent', 'failed')).toBe(false)
  const readBy = [{ userId: 'u', name: 'Alex', timestamp: 5, exact: true }]
  expect(messengerDeliveryState({ readBy })).toBe('read')
  expect(messengerDeliveryState({ readBy, bridgeStatus: 'failed' })).toBe('failed')
  expect(messengerDeliveryState({ pending: true })).toBe('sending')
  expect(messengerDeliveryState({ bridgeStatus: 'pending' })).toBe('sending')
  expect(messengerDeliveryState({ bridgeStatus: 'delivered' })).toBe('received')
  expect(messengerDeliveryState({})).toBe('sent')
})

it('avoids repeating filenames in attachment notifications', () => {
  const file = { name: ' report.pdf ', image: false }
  expect(messengerAttachmentNotificationText('report.pdf', file)).toBe('report.pdf')
  expect(messengerAttachmentNotificationText(' Draft ', file)).toBe('report.pdf · Draft')
  expect(messengerAttachmentNotificationText('', { name: '', image: false })).toBe('Attachment')
  expect(messengerAttachmentNotificationText('photo.jpg', { name: 'photo.jpg', image: true })).toBe('Photo')
  expect(messengerAttachmentNotificationText('View', { name: 'photo.jpg', image: true })).toBe('View')
})
