// What lottie-web wants of a page, for it to draw in a worker. It is to be
// imported first, as lottie-web looks for these as it is loaded.

const page = {
  // Has it leave out what takes SVG filters, which workers don't have.
  _isProxy: true,
  readyState: 'complete',
  createElement: (tag: string) => {
    if (tag !== 'canvas') throw new Error(`no ${tag} here`)
    return new OffscreenCanvas(1, 1)
  },
  getElementsByTagName: () => [],
  getElementsByClassName: () => [],
}

Object.assign(globalThis, { window: globalThis, document: page })

export {}
