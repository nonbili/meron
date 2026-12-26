import { describe, expect, it } from 'bun:test'
import { contextualErrorMessage, errorDetails, plainError } from './errors'

describe('plain errors', () => {
  it('says what went wrong and keeps the technical text', () => {
    const raw = 'sidecar account.connect error: dns lookup: failed to lookup address information'
    const message = plainError(raw)
    expect(message).toBe("Couldn't find the server. Check the server name and your internet connection.")
    expect(errorDetails(message)).toBe(raw)
  })

  it('names the common failures', () => {
    expect(plainError('tcp connect: connect 192.0.2.1:465: Connection refused (os error 111)')).toContain('refused')
    expect(plainError('IMAP login: [AUTHENTICATIONFAILED] Invalid credentials')).toContain('password')
  })

  it('leaves other errors as they are, without the engine prefix', () => {
    expect(plainError('sidecar mail.send error: mailbox is full')).toBe('mailbox is full')
    expect(plainError('A name is needed')).toBe('A name is needed')
    expect(errorDetails('A name is needed')).toBeUndefined()
  })

  it('keeps what was being done in front', () => {
    const message = contextualErrorMessage(new Error('tcp connect: Connection refused'), 'Send failed')
    expect(message).toBe('Send failed: The server refused the connection. Check the server name and port.')
    expect(errorDetails(message)).toBe('Send failed: tcp connect: Connection refused')
  })
})
