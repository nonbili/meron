// An OpenID Connect provider for the gateway to have users sign in at: whoever
// gives an address on its page is signed in as its owner. On `localhost`, which
// to a browser is another site than the gateway's 127.0.0.1, as a provider's is.
import { createHash, createSign, generateKeyPairSync, randomUUID } from 'node:crypto'
import http from 'node:http'
import type { AddressInfo } from 'node:net'
import { onCleanup } from './cleanup'

export const OIDC_CLIENT = { id: 'meron', secret: 'e2e client secret' }

const base64url = (value: string) => Buffer.from(value).toString('base64url')

/** Starts it, and returns its issuer URL. */
export async function startOidcProvider(): Promise<string> {
  const { privateKey, publicKey } = generateKeyPairSync('rsa', { modulusLength: 2048 })
  const codes = new Map<string, { email: string; asked: URLSearchParams }>()
  let issuer = ''

  const idToken = (email: string, asked: URLSearchParams) => {
    const now = Math.floor(Date.now() / 1000)
    const claims = {
      iss: issuer,
      aud: OIDC_CLIENT.id,
      sub: createHash('sha256').update(email).digest('hex'),
      email,
      nonce: asked.get('nonce'),
      iat: now,
      exp: now + 60,
    }
    const signed = `${base64url(JSON.stringify({ alg: 'RS256', kid: 'e2e' }))}.${base64url(JSON.stringify(claims))}`
    return `${signed}.${createSign('RSA-SHA256').update(signed).sign(privateKey, 'base64url')}`
  }

  const server = http.createServer(async (request, response) => {
    const url = new URL(request.url ?? '/', issuer)
    const json = (body: unknown, status = 200) => {
      response.writeHead(status, { 'Content-Type': 'application/json' }).end(JSON.stringify(body))
    }
    let body = ''
    for await (const chunk of request) body += chunk
    const form = new URLSearchParams(body)

    switch (`${request.method} ${url.pathname}`) {
      case 'GET /.well-known/openid-configuration':
        return json({
          issuer,
          authorization_endpoint: `${issuer}/authorize`,
          token_endpoint: `${issuer}/token`,
          jwks_uri: `${issuer}/keys`,
          id_token_signing_alg_values_supported: ['RS256'],
        })
      case 'GET /keys':
        return json({ keys: [{ ...publicKey.export({ format: 'jwk' }), kid: 'e2e', alg: 'RS256', use: 'sig' }] })
      case 'GET /authorize':
        response.writeHead(200, { 'Content-Type': 'text/html' }).end(
          `<!DOCTYPE html><title>Provider</title><form method="post">
          <input name="email" aria-label="Account"><button>Allow</button><button name="deny" value="1">Deny</button></form>`,
        )
        return
      case 'POST /authorize': {
        const back = new URL(url.searchParams.get('redirect_uri') ?? '')
        back.searchParams.set('state', url.searchParams.get('state') ?? '')
        if (form.get('deny')) {
          back.searchParams.set('error', 'access_denied')
        } else {
          const code = randomUUID()
          codes.set(code, { email: form.get('email') ?? '', asked: url.searchParams })
          back.searchParams.set('code', code)
        }
        response.writeHead(302, { Location: back.href }).end()
        return
      }
      case 'POST /token': {
        const code = form.get('code') ?? ''
        const grant = codes.get(code)
        codes.delete(code)
        const client = Buffer.from((request.headers.authorization ?? '').replace('Basic ', ''), 'base64').toString()
        const expected = new URLSearchParams([[OIDC_CLIENT.id, OIDC_CLIENT.secret]]).toString().replace('=', ':')
        const challenge = createHash('sha256').update(form.get('code_verifier') ?? '').digest('base64url')
        if (!grant || client !== expected || challenge !== grant.asked.get('code_challenge')) {
          return json({ error: 'invalid_grant' }, 400)
        }
        return json({ access_token: 'unused', token_type: 'Bearer', id_token: idToken(grant.email, grant.asked) })
      }
      default:
        response.writeHead(404).end()
    }
  })
  await new Promise<void>((resolve) => server.listen(0, 'localhost', resolve))
  onCleanup(() => {
    server.closeAllConnections()
    server.close()
  })
  issuer = `http://localhost:${(server.address() as AddressInfo).port}`
  return issuer
}
