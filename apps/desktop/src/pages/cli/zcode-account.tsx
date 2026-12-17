import { api } from '@/api'
import type { CliAccountRequest } from '@/bindings'
import { SettingRow } from '@/components/shared/setting-row'
import { translate, useI18n } from '@/i18n'
import { cliLoginError } from '@/lib/cli-login-errors'
import { useToast } from '@/lib/use-toast'
import { Button } from '@/ui/components/button'
import { SurfaceCard } from '@/ui/components/surface-card'
import { useEffect, useRef, useState } from 'react'
import { Dialog } from 'radix-ui'
import { LoginDialog } from './login-dialog'
import type { useCliLogin } from './use-cli-login'

const providers = {
  bigmodel: 'zcode.bigmodel',
  zai: 'zcode.zai',
} as const
type Provider = keyof typeof providers

type AccountConfig = { provider: Provider | null } | { error: unknown }

export function ZcodeAccount({
  path,
  disabled,
  login,
}: {
  path: string | null
  disabled: boolean
  login: ReturnType<typeof useCliLogin>
}) {
  const { t } = useI18n()
  const notify = useToast()
  const attempt = login.attempts.zcode
  const current = path === attempt?.request.resolved_path ? attempt : undefined
  const waiting = attempt?.status === 'pending'
  const [dialog, setDialog] = useState<'choose' | 'progress' | 'logout' | null>(
    null,
  )
  const [signingOut, setSigningOut] = useState(false)
  const [signOutError, setSignOutError] = useState<{ cause: unknown } | null>(
    null,
  )
  const [refresh, setRefresh] = useState(0)
  const [accountConfig, setAccountConfig] = useState<{
    path: string
    value: AccountConfig
  } | null>(null)
  const signIn = useRef<HTMLButtonElement>(null)
  const { setDialogVisible } = login

  useEffect(() => () => setDialogVisible('zcode', false), [setDialogVisible])
  useEffect(() => {
    if (!path || waiting || disabled || signingOut) return
    let active = true
    let request = 0
    const readAccount = () => {
      const id = ++request
      const isCurrent = () => active && id === request
      void api.cliAccount({ cli_id: 'zcode', resolved_path: path }).then(
        (result) => {
          if (!isCurrent()) return
          if (result === null || result === 'bigmodel' || result === 'zai') {
            setAccountConfig({ path, value: { provider: result } })
          } else {
            setAccountConfig({
              path,
              value: { error: { code: 'cli_account_unavailable' } },
            })
          }
        },
        (error: unknown) => {
          if (isCurrent()) setAccountConfig({ path, value: { error } })
        },
      )
    }
    readAccount()
    window.addEventListener('focus', readAccount)
    return () => {
      active = false
      window.removeEventListener('focus', readAccount)
    }
  }, [attempt, disabled, path, refresh, signingOut, waiting])

  const savedAccount = accountConfig?.path === path ? accountConfig.value : null
  const savedProvider =
    savedAccount && 'provider' in savedAccount ? savedAccount.provider : null
  const hasAccountError = savedAccount !== null && 'error' in savedAccount
  const provider = attempt?.request.provider === 'zai' ? 'zai' : 'bigmodel'
  const account = t(providers[provider])
  const loginMessage =
    current?.status === 'error' || current?.status === 'timeout'
      ? current.message()
      : null
  const accountRequest: CliAccountRequest | null =
    path && !disabled ? { cli_id: 'zcode', resolved_path: path } : null
  const available = !!accountRequest && !waiting && !signingOut
  const needsAuthorization =
    savedAccount !== null &&
    'provider' in savedAccount &&
    savedAccount.provider === null
  const showDialog = (next: typeof dialog) => {
    setSignOutError(null)
    setDialogVisible('zcode', next !== null)
    setDialog(next)
  }
  const start = (selected: Provider) => {
    if (!available || !accountRequest || !needsAuthorization) return
    showDialog('progress')
    void login.start(
      { ...accountRequest, provider: selected },
      {
        successMessage: ({ model }) =>
          model
            ? translate('zcode.loginSuccess', {
                model,
                provider: translate(providers[selected]),
              })
            : undefined,
        invalidResponse: 'zcode.loginInvalid',
      },
    )
  }
  const signOut = async () => {
    if (!available || !accountRequest || !savedProvider) return
    setSignOutError(null)
    setSigningOut(true)
    try {
      await api.cliLogout(accountRequest)
      setAccountConfig({
        path: accountRequest.resolved_path,
        value: { provider: null },
      })
      login.clearAttempt('zcode')
      showDialog(null)
      notify({
        tone: 'success',
        message: () => translate('cliLogin.signedOut'),
      })
    } catch (error) {
      setSignOutError({ cause: error })
    } finally {
      setSigningOut(false)
    }
  }

  const accountAction = waiting
    ? 'cliLogin.viewStatus'
    : savedProvider
      ? 'cliLogin.signOut'
      : hasAccountError
        ? 'common.retry'
        : 'zcode.chooseLogin'

  return (
    <SurfaceCard padding="none">
      <SettingRow
        title={t('zcode.plan')}
        hint={t('zcode.bundledAccountHint')}
        description={
          <div aria-live="polite">
            <p>{t('zcode.bundledAccountDescription')}</p>
            {savedProvider && <div>{t(providers[savedProvider])}</div>}
            {waiting
              ? t('zcode.waitForAccount', { account })
              : hasAccountError
                ? cliLoginError(savedAccount.error)
                : !accountRequest
                  ? t('cliLogin.unavailable')
                  : !savedAccount
                    ? t('zcode.readingAccount')
                    : !savedProvider
                      ? (loginMessage ?? t('zcode.noAccount'))
                      : null}
          </div>
        }
        responsive
      >
        {(waiting || (accountRequest && savedAccount)) && (
          <Button
            ref={signIn}
            type="button"
            size="sm"
            preset={
              accountAction === 'cliLogin.signOut' ? 'destructive' : 'outline'
            }
            aria-haspopup={hasAccountError && !waiting ? undefined : 'dialog'}
            disabled={waiting ? dialog !== null : !available}
            onClick={() => {
              if (waiting) showDialog('progress')
              else if (savedProvider) showDialog('logout')
              else if (hasAccountError) setRefresh((value) => value + 1)
              else showDialog('choose')
            }}
          >
            {t(accountAction)}
          </Button>
        )}
      </SettingRow>
      <LoginDialog
        account={account}
        attempt={attempt}
        open={dialog !== null}
        selection={
          dialog === 'choose'
            ? {
                title: t('zcode.chooseLogin'),
                description: t('zcode.loginHint'),
                actions: (Object.keys(providers) as Provider[]).map(
                  (option) => (
                    <Button
                      key={option}
                      type="button"
                      preset="outline"
                      disabled={!available || !needsAuthorization}
                      onClick={() => start(option)}
                    >
                      {t('cliLogin.signInTo', {
                        account: t(providers[option]),
                      })}
                    </Button>
                  ),
                ),
              }
            : dialog === 'logout'
              ? {
                  title: t('cliLogin.signOut'),
                  description: t('zcode.signOutWarning'),
                  actions: (
                    <>
                      {signOutError && (
                        <p role="alert" className="text-xs text-danger">
                          {cliLoginError(signOutError.cause)}
                        </p>
                      )}
                      <div className="flex justify-end gap-2">
                        <Dialog.Close asChild>
                          <Button
                            type="button"
                            preset="outline"
                            disabled={signingOut}
                          >
                            {t('common.cancel')}
                          </Button>
                        </Dialog.Close>
                        <Button
                          type="button"
                          preset="destructive"
                          disabled={!available || !savedProvider}
                          onClick={() => void signOut()}
                        >
                          {t(
                            signingOut
                              ? 'cliLogin.signingOut'
                              : 'cliLogin.signOut',
                          )}
                        </Button>
                      </div>
                    </>
                  ),
                }
              : undefined
        }
        closeDisabled={signingOut}
        retryDisabled={!available || !needsAuthorization || !current}
        onClose={() => !signingOut && showDialog(null)}
        onRetry={() => start(provider)}
        onCloseAutoFocus={(event) => {
          event.preventDefault()
          signIn.current?.focus()
        }}
      />
    </SurfaceCard>
  )
}
