import { useTranslation } from '../../lib/i18n'

const labels = {
  title: 'Scheduled',
  sendLater: 'Send later',
  sendOptions: 'More send options',
  tomorrowMorning: 'Tomorrow morning',
  tomorrowAfternoon: 'Tomorrow afternoon',
  mondayMorning: 'Monday morning',
  pickTime: 'Pick date and time…',
  noSubject: 'Schedule this message without a subject?',
  sendNow: 'Send now',
  reschedule: 'Reschedule',
  date: 'Date',
  time: 'Time',
  laterToday: 'Later today',
  invalidTime: 'Choose a valid time in the future.',
  timing:
    'Meron sends at the scheduled time if it’s running and online. Otherwise, it sends the next time it’s running and online.',
  saved: 'Message scheduled',
  loading: 'Loading scheduled messages…',
  empty: 'No scheduled messages',
  queued: 'Scheduled',
  retrying: 'Waiting to retry',
  sending: 'Sending…',
  failed: 'Send failed',
  uncertain: 'Delivery unconfirmed',
  confirmDuplicate: 'The mail server may have already received this message. Sending it again may deliver a duplicate.',
  partial: 'Sent, with problems for some recipients',
  cancelling: 'Restoring draft…',
  cancelled: 'Send cancelled. Draft still needs to be restored.',
  cancelToDraft: 'Cancel and return to Drafts',
  restoreDraft: 'Restore draft',
  restored: 'Message returned to Drafts',
  dismiss: 'Remove from list',
  orphaned: 'Sending account removed',
  unsaved: 'Sent, but not saved to Sent',
  unsavedHint:
    'The message went out, but its copy is missing from your Sent folder. This is the only record of it in Meron.',
  sent: 'Scheduled message sent to {to}',
  attention: 'Scheduled messages need attention',
  discardMessage: 'Discard message',
  confirmDiscard: 'Permanently discard this message from Scheduled?',
  select: 'Select a message to see it',
  back: 'Back',
  sendsAt: 'Sends {time}',
  tomorrow: 'Tomorrow',
  moreActions: 'More actions',
  attachments: 'Attachments',
}

const sharedKeys: Partial<Record<keyof typeof labels, string>> = {
  failed: 'compose.toast.sendFailed',
  back: 'buttons.back',
  moreActions: 'chat.moreActions',
  attachments: 'chat.attachments',
}

export function useScheduledTranslation() {
  const { t } = useTranslation()
  return (key: keyof typeof labels, values?: Record<string, string>) =>
    t(sharedKeys[key] ?? `scheduled.${key}`, { defaultValue: labels[key], ...values })
}
