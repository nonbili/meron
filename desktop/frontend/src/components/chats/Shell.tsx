import { X } from 'lucide-react'
import type { ReactNode } from 'react'
import { IconButton } from '../button/IconButton'
import { Dialog } from '../dialog/Dialog'
import { useChatLabels } from './labels'

export function Shell({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const label = useChatLabels()
  return (
    <Dialog
      onClose={onClose}
      aria-label={title}
      backdropClassName="z-[100] bg-black/35"
      className="flex max-w-sm flex-col gap-4 p-6"
    >
      <div className="flex items-center justify-between gap-4">
        <h2 className="text-[0.9375rem] font-bold">{title}</h2>
        <IconButton icon={X} iconSize={15} size="sm" label={label('close')} onClick={onClose} />
      </div>
      {children}
    </Dialog>
  )
}

export const Problem = ({ children }: { children: string }) =>
  children && (
    <p role="alert" className="text-xs break-words text-rose-500">
      {children}
    </p>
  )
