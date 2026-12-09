// Whether the page is the web version, served to a web browser. Kept apart
// from lib/wails, which sets it: importing the Wails runtime hooks into the
// page, which code that only asks has no business doing.

let check: Promise<boolean> = Promise.resolve(false)
let known = false

export const isServedToWebBrowser = () => check

/** The answer once it is in; false until then. */
export const servedToWebBrowserKnown = () => known

export function setServedToWebBrowser(web: boolean | Promise<boolean>) {
  check = Promise.resolve(web)
  void check.then((value) => {
    known = value
  })
}
