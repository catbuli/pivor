import { api } from '@/api'
import type { CliId, CliLoginRequest, CliLoginResult } from '@/bindings'
import { translate, type MessageKey } from '@/i18n'
import { cliLoginError, cliLoginErrorCode } from '@/lib/cli-login-errors'
import { useToast } from '@/lib/use-toast'
import { useCallback, useRef, useState } from 'react'

type LoginOutcome = { message: () => string } & (
  { status: 'success' } | { status: 'error' | 'timeout' }
)

export type CliLoginAttempt = { request: CliLoginRequest } & (
  { status: 'pending' } | LoginOutcome
)

export function useCliLogin() {
  const notify = useToast()
  const [attempts, setAttempts] = useState<
    Partial<Record<CliId, CliLoginAttempt>>
  >({})
  const pending = useRef(new Set<CliId>())
  const visibleDialogs = useRef(new Set<CliId>())

  const setDialogVisible = useCallback((id: CliId, visible: boolean) => {
    if (visible) visibleDialogs.current.add(id)
    else visibleDialogs.current.delete(id)
  }, [])

  function clearAttempt(id: CliId) {
    setAttempts((current) => ({ ...current, [id]: undefined }))
  }

  async function start(
    request: CliLoginRequest,
    options: {
      successMessage?: (result: CliLoginResult) => string | undefined
      invalidResponse?: MessageKey
    },
  ) {
    const id = request.cli_id
    if (pending.current.has(id)) return
    pending.current.add(id)
    setAttempts((current) => ({
      ...current,
      [id]: { request, status: 'pending' },
    }))

    let outcome: LoginOutcome
    try {
      const result = await api.cliLogin(request)
      outcome = {
        status: 'success',
        message: () =>
          options.successMessage?.(result) ?? translate('cliLogin.success'),
      }
    } catch (error) {
      outcome = {
        status:
          cliLoginErrorCode(error) === 'cli_login_timeout'
            ? 'timeout'
            : 'error',
        message: () => cliLoginError(error, options.invalidResponse),
      }
    }

    pending.current.delete(id)
    setAttempts((current) => ({ ...current, [id]: { request, ...outcome } }))
    if (!visibleDialogs.current.has(id))
      notify({
        tone: outcome.status === 'success' ? 'success' : 'error',
        message: outcome.message,
      })
  }

  return { attempts, start, setDialogVisible, clearAttempt }
}
