import { useTranslation } from '../../lib/i18n'
import { BookUser, ReplyAll, Send, SpellCheck, Quote, Type } from 'lucide-react'
import { useValue } from '@legendapp/state/react'
import {
  settings$,
  sendShortcutLabel,
  type ComposeFormat,
  type SendShortcut,
  type SuggestContactsFrom,
} from '../../states/settings'
import { SegmentedRow, SelectRow, SettingsGroup, ToggleRow } from './AccountSettingsRows'
import { SignatureSettingsSection } from './SignatureSettingsCard'

const SEND_SHORTCUT_OPTIONS: { value: SendShortcut; label: string }[] = [
  { value: 'enter', label: sendShortcutLabel('enter') },
  { value: 'mod_enter', label: sendShortcutLabel('mod_enter') },
]

export function SettingsComposerSection() {
  const { t } = useTranslation()
  const sendShortcut = useValue(settings$.sendShortcut)
  const spellCheck = useValue(settings$.spellCheck)
  const quoteReplies = useValue(settings$.quoteReplies)
  const defaultReply = useValue(settings$.defaultReply)
  const composeFormat = useValue(settings$.composeFormat)
  const suggestFrom = useValue(settings$.suggestContactsFrom)

  return (
    <div className="flex flex-col gap-4">
      <SettingsGroup title={t('settings.sections.general')}>
        <ToggleRow
          icon={<SpellCheck size={15} />}
          title={t('settings.composer.spellCheck')}
          hint={t('settings.composer.spellCheckHint')}
          checked={spellCheck}
          onChange={() => settings$.spellCheck.set(!spellCheck)}
        />
        <SegmentedRow
          icon={<ReplyAll size={15} />}
          title={t('settings.composer.defaultReply')}
          hint={t('settings.composer.defaultReplyHint')}
          value={defaultReply}
          options={[
            { value: 'reply', label: t('chat.actions.reply') },
            { value: 'all', label: t('chat.actions.replyAll') },
          ]}
          onChange={(value) => settings$.defaultReply.set(value)}
        />
        <ToggleRow
          icon={<Quote size={15} />}
          title={t('settings.composer.quoteReplies')}
          hint={t('settings.composer.quoteRepliesHint')}
          checked={quoteReplies}
          onChange={() => settings$.quoteReplies.set(!quoteReplies)}
        />
        <SelectRow
          icon={<Type size={15} />}
          title={t('settings.composer.format')}
          hint={t('settings.composer.formatHint')}
          value={composeFormat}
          options={[
            { value: 'auto', label: t('settings.composer.formatAuto') },
            { value: 'rich', label: t('composer.modes.richText') },
            { value: 'plain', label: t('composer.modes.plainText') },
          ]}
          onChange={(value) => settings$.composeFormat.set(value as ComposeFormat)}
        />
        <SelectRow
          icon={<BookUser size={15} />}
          title={t('settings.composer.suggestFrom')}
          hint={t('settings.composer.suggestFromHint')}
          value={suggestFrom}
          options={[
            { value: 'everyone', label: t('settings.composer.suggestFromEveryone') },
            { value: 'written', label: t('settings.composer.suggestFromWritten') },
            { value: 'none', label: t('settings.composer.suggestFromNone') },
          ]}
          onChange={(value) => settings$.suggestContactsFrom.set(value as SuggestContactsFrom)}
        />
        <SegmentedRow
          icon={<Send size={15} />}
          title={t('settings.composer.sendMessageWith')}
          hint={
            sendShortcut === 'enter'
              ? t('settings.composer.sendShortcutEnterHint')
              : t('settings.composer.sendShortcutModHint', { shortcut: sendShortcutLabel('mod_enter') })
          }
          value={sendShortcut}
          options={SEND_SHORTCUT_OPTIONS}
          onChange={(value) => settings$.sendShortcut.set(value)}
        />
      </SettingsGroup>

      <SignatureSettingsSection />
    </div>
  )
}
