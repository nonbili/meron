import { AccountDialog } from '../dialog/AccountDialog'
import { ProfileSwitcher } from '../sidenav/ProfileSwitcher'

export function SetupScreen() {
  return (
    <main className="relative flex h-full w-full flex-col items-center overflow-y-auto bg-app px-6 py-10 text-primary">
      <AccountDialog variant="setup" />
      {/* A profile with no account yet, or none left (removed on another
        device): the other profiles stay a click away. */}
      <div className="absolute bottom-4 left-4">
        <ProfileSwitcher
          setup
          className="flex h-9 max-w-64 cursor-pointer items-center gap-2 rounded-lg px-3 text-sm text-secondary transition-colors hover:bg-hover hover:text-primary"
        />
      </div>
    </main>
  )
}
