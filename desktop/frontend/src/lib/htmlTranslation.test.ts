import { describe, expect, it } from 'bun:test'
import { prepareHtmlTranslation } from './htmlTranslation'

const HEAD = '<!doctype html><html><head></head><body>'
const doc = (body: string) => HEAD + body + '</body></html>'
const bodyOf = (html: string) => html.slice(HEAD.length, -'</body></html>'.length)
const spans = (...items: [number, string][]) =>
  items.map(([id, text]) => `<span data-i="${id}">${text}</span>`).join('')

function translate(body: string, output: string) {
  const prepared = prepareHtmlTranslation(doc(body))!
  expect(prepared).not.toBeNull()
  const result = prepared.apply(output)!
  expect(result).not.toBeNull()
  return { ...result, body: bodyOf(result.html), projection: prepared.projection }
}

describe('prepareHtmlTranslation', () => {
  it('keeps inline formatting when spans come back in order', () => {
    const out = translate(
      '<p>Bonjour <a href="https://example.invalid/x">monde</a></p>',
      `<p>${spans([0, 'Hello '], [1, 'world'])}</p>`,
    )
    expect(out.body).toBe('<p>Hello <a href="https://example.invalid/x">world</a></p>')
    expect(out.text).toBe('Hello world')
    expect(out.changed).toBe(true)
  })

  it('keeps the spacing Bergamot returns between spans', () => {
    const body = "<p>Merci d'<b>envoyer</b> votre réponse.</p>"
    expect(translate(body, `<p>${spans([0, 'Please '], [1, 'send'], [2, ' your reply.'])}</p>`).body).toBe(
      '<p>Please <b>send</b> your reply.</p>',
    )
    expect(translate(body, `<p>${spans([0, 'Please'])} ${spans([1, 'send'], [2, ' your reply.'])}</p>`).body).toBe(
      '<p>Please <b>send</b> your reply.</p>',
    )
  })

  it('merges a span repeated next to itself and accepts empty spans', () => {
    const out = translate(
      '<p>会議は<b>月曜日</b>に変更されました。</p>',
      `<p>${spans([0, 'The meeting'], [0, ' has been moved'], [1, ''], [2, ' to Monday.'])}</p>`,
    )
    expect(out.body).toBe('<p>The meeting has been moved<b></b> to Monday.</p>')
  })

  it('flattens only the paragraph whose spans were reordered', () => {
    const out = translate(
      '<p>La <b>nouvelle</b> voiture <i>rouge</i> est arrivée.</p><p>Bonjour <b>monde</b></p>',
      `<p>${spans([0, 'The '], [1, 'new '], [3, 'red'], [2, ' car'], [4, ' has arrived.'])}</p>` +
        `<p>${spans([5, 'Hello '], [6, 'world'])}</p>`,
    )
    expect(out.body).toBe('<p>The new red car has arrived.<b></b><i></i></p><p>Hello <b>world</b></p>')
    expect(out.text).toBe('The new red car has arrived.\n\nHello world')
  })

  it('flattens repeated and missing spans', () => {
    expect(
      translate(
        '<p>No <b>lo</b> necesito.</p>',
        `<p>${spans([2, "I don't"], [0, ' '], [2, 'need'], [1, ' it'], [2, '.'])}</p>`,
      ).body,
    ).toBe("<p>I don't need it.<b></b></p>")
    expect(
      translate(
        '<p>Je ne <b>sais</b> pas si la réunion aura lieu.</p>',
        `<p>${spans([0, "I don't "], [2, 'know if the meeting will take place.'])}</p>`,
      ).body,
    ).toBe("<p>I don't know if the meeting will take place.<b></b></p>")
  })

  it('keeps the text of a flattened paragraph inside a link that holds all of it', () => {
    const out = translate(
      '<p>Voir <a href="https://example.invalid/x">la <b>nouvelle</b> page</a></p>',
      `<p>${spans([0, 'See '], [2, 'the new'], [1, ' page'])}</p>`,
    )
    expect(out.body).toBe('<p>See the new page<a href="https://example.invalid/x"><b></b></a></p>')
  })

  it('sends numbers with the sentence but leaves letterless paragraphs alone', () => {
    const body = '<p>Vous devez payer <b>50 €</b> avant vendredi.</p><p>12:30</p>'
    const out = translate(body, `<p>${spans([0, 'You must pay '], [1, '€50'], [2, ' before Friday.'])}</p>`)
    expect(out.projection).toContain('50 €')
    expect(out.projection).not.toContain('12:30')
    expect(out.body).toBe('<p>You must pay <b>€50</b> before Friday.</p><p>12:30</p>')
  })

  it('translates blockquotes and bare pre, but not detected quotes or code', () => {
    const prepared = prepareHtmlTranslation(
      doc(
        '<p>Salut</p><blockquote><div>corps indenté</div></blockquote><pre>ligne un\nligne deux\n</pre>' +
          '<pre><code>const a = 1</code></pre><div data-meron-quote>Ancien message</div>',
      ),
    )!
    expect(prepared.projection).toBe(
      `<p>${spans([0, 'Salut'])}</p><p>${spans([1, 'corps indenté'])}</p>` +
        `<p>${spans([2, 'ligne un\n'])}</p><p>${spans([3, 'ligne deux\n'])}</p>`,
    )
    const out = prepared.apply(
      `<p>${spans([0, 'Hi'])}</p><p>${spans([1, 'indented body'])}</p>` +
        `<p>${spans([2, 'line one'])}</p><p>${spans([3, 'line two'])}</p>`,
    )!
    expect(bodyOf(out.html)).toBe(
      '<p>Hi</p><blockquote><div>indented body</div></blockquote><pre>line one\nline two\n</pre>' +
        '<pre><code>const a = 1</code></pre><div data-meron-quote="">Ancien message</div>',
    )
  })

  it('starts a paragraph at <br> and spaces apart words split by skipped nodes', () => {
    const prepared = prepareHtmlTranslation(doc('<div>Bonjour<br>Merci <b>beaucoup</b> <i>vraiment</i></div>'))!
    expect(prepared.projection).toBe(
      `<p>${spans([0, 'Bonjour'])}</p><p>${spans([1, 'Merci '], [2, 'beaucoup'])} ${spans([3, 'vraiment'])}</p>`,
    )
    const out = prepared.apply(
      `<p>${spans([0, 'Hello'])}</p><p>${spans([1, 'Thank you '], [2, 'very much'])} ${spans([3, 'really'])}</p>`,
    )!
    expect(bodyOf(out.html)).toBe('<div>Hello<br>Thank you <b>very much</b> <i>really</i></div>')
  })

  it('keeps the source spacing around skipped inline code', () => {
    const out = translate(
      '<p>Lancez <code>npm install</code> puis redémarrez.</p>',
      `<p>${spans([0, 'Run'])} ${spans([1, 'then restart.'])}</p>`,
    )
    expect(out.projection).not.toContain('npm')
    expect(out.body).toBe('<p>Run <code>npm install</code> then restart.</p>')
  })

  it('falls back to plain text when a reordered paragraph cannot be flattened', () => {
    const swapped = prepareHtmlTranslation(
      doc('<p><a href="https://example.invalid/a">Un</a></p><p><a href="https://example.invalid/b">Deux</a></p>'),
    )!
    expect(swapped.apply(`<p>${spans([1, 'Two'])}</p><p>${spans([0, 'One'])}</p>`)).toBeNull()
    const code = prepareHtmlTranslation(doc('<p>Lancez <code>npm install</code> puis redémarrez.</p>'))!
    expect(code.apply(`<p>${spans([1, 'then restart'])} ${spans([0, 'Run'])}</p>`)).toBeNull()
  })

  it('leaves the body untouched when a later paragraph is rejected', () => {
    const source = doc('<p>Un <b>deux</b></p><p>Trois</p>')
    const prepared = prepareHtmlTranslation(source)!
    expect(prepared.apply(`<p>${spans([1, 'two'], [0, 'One '])}</p><p><b>Three</b></p>`)).toBeNull()
    expect(prepared.apply(`<p>${spans([0, 'Un '], [1, 'deux'])}</p><p>${spans([2, 'Trois'])}</p>`)!.html).toBe(source)
  })

  it('reports an unchanged result for a projection returned as is', () => {
    const prepared = prepareHtmlTranslation(doc('<p><b>Hello</b> <i>world</i></p>'))!
    expect(prepared.apply(prepared.projection)!.changed).toBe(false)
  })

  it('never flattens a paragraph ahead of an earlier line', () => {
    const out = translate(
      '<p><b>Premier<br>Deuxième</b> troisième</p>',
      `<p>${spans([0, 'First'])}</p><p>${spans([2, 'third'], [1, ' second'])}</p>`,
    )
    expect(out.body).toBe('<p><b>First<br>third second</b></p>')
  })

  it('keeps skipped code and quotes out of place in the plain-text result', () => {
    const out = translate(
      '<p>Lancez <code>npm install</code> puis redémarrez.</p><div data-meron-quote>Ancien</div>',
      `<p>${spans([0, 'Run'])} ${spans([1, 'then restart.'])}</p>`,
    )
    expect(out.text).toBe('Run npm install then restart.')
  })

  it('keeps hidden content out of the plain-text result', () => {
    const out = translate(
      '<p style="display:none">Aperçu caché</p><p hidden>Secret</p><p>Bonjour</p>',
      `<p>${spans([0, 'Hello'])}</p>`,
    )
    expect(out.text).toBe('Hello')
    expect(out.body).toContain('Aperçu caché')
  })

  it('stops projecting a message past the request limit', () => {
    const started = performance.now()
    expect(prepareHtmlTranslation(doc(`<pre>${'ligne de journal\n'.repeat(200_000)}</pre>`))).toBeNull()
    expect(performance.now() - started).toBeLessThan(1000)
  })

  it('stops walking a huge block of blank lines', () => {
    const started = performance.now()
    expect(prepareHtmlTranslation(doc(`<pre>${'\n'.repeat(200_000)}Bonjour</pre>`))).toBeNull()
    expect(performance.now() - started).toBeLessThan(1000)
  })

  it('splits long whitespace runs quickly', () => {
    const started = performance.now()
    expect(prepareHtmlTranslation(doc(`<p>a${' '.repeat(100_000)}b</p>`))).toBeNull()
    expect(performance.now() - started).toBeLessThan(1000)
  })

  it('never flattens a paragraph into a link holding only part of it', () => {
    const prepared = prepareHtmlTranslation(
      doc('<p><a href="https://example.invalid/x">Premier<br>Deuxième</a> troisième</p>'),
    )!
    expect(prepared.apply(`<p>${spans([0, 'First'])}</p><p>${spans([2, 'third'], [1, ' second'])}</p>`)).toBeNull()
  })

  it('never flattens text across an inline image', () => {
    const prepared = prepareHtmlTranslation(
      doc('<p>Cliquez <img src="https://example.invalid/i.png" alt=""> ici <b>maintenant</b></p>'),
    )!
    expect(prepared.apply(`<p>${spans([0, 'Click'])} ${spans([2, 'now'], [1, ' here'])}</p>`)).toBeNull()
  })

  it('translates text directly in the body', () => {
    expect(translate('Bonjour', `<p>${spans([0, 'Hello'])}</p>`).body).toBe('Hello')
  })

  it('never copies translated markup or attributes', () => {
    const out = translate(
      '<p>Bonjour</p>',
      '<p><span data-i="0"><img src="https://example.invalid/x" onerror="alert(1)">Hello</span></p>',
    )
    expect(out.body).toBe('<p>Hello</p>')
  })

  it('rejects a result whose paragraphs do not line up', () => {
    const prepared = prepareHtmlTranslation(doc('<p>Un</p><p>Deux</p>'))!
    expect(prepared.apply(`<p>${spans([0, 'One'])}</p>`)).toBeNull()
    expect(prepared.apply(`<p>${spans([0, 'One'])}</p><p></p>`)).toBeNull()
    expect(prepared.apply(`<p>${spans([0, 'One'])}</p><div>${spans([1, 'Two'])}</div>`)).toBeNull()
  })
})
