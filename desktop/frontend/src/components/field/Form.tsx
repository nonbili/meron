import { forwardRef, type FormHTMLAttributes } from 'react'

import { submitFormOnShortcut } from '../../lib/submitShortcut'

/**
 * A <form> that Ctrl+Enter (Cmd+Enter on a Mac) submits from any of its
 * fields, by pressing its submit button, as every form in Meron does (see
 * spec/forms.json). Use it in place of <form>.
 */
export const Form = forwardRef<HTMLFormElement, FormHTMLAttributes<HTMLFormElement>>(function Form(
  { onKeyDown, ...props },
  ref,
) {
  return (
    <form
      ref={ref}
      {...props}
      onKeyDown={(event) => {
        onKeyDown?.(event)
        if (!event.defaultPrevented) submitFormOnShortcut(event)
      }}
    />
  )
})
