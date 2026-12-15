import { translate, type MessageKey } from '@/i18n/locale'

export function cliLoginErrorCode(error: unknown) {
  return error && typeof error === 'object' && 'code' in error
    ? error.code
    : null
}

export function cliLoginError(
  error: unknown,
  invalidResponse: MessageKey = 'cliLogin.invalidResponse',
) {
  switch (cliLoginErrorCode(error)) {
    case 'cli_login_route_unavailable':
      return translate('cliLogin.routeUnavailable')
    case 'cli_account_route_unavailable':
      return translate('cliLogin.accountRouteUnavailable')
    case 'cli_account_unavailable':
      return translate('cliLogin.accountUnavailable')
    case 'cli_logout_failed':
      return translate('cliLogin.signOutFailed')
    case 'service_version_mismatch':
    case 'incompatible_service':
      return translate('service.switchRequired')
    case 'instance_mismatch':
      return translate('service.reviewAgain')
    case 'service_unavailable':
    case 'service_stopping':
    case 'invalid_discovery':
      return translate('cliLogin.serviceUnavailable')
    case 'unsupported_capability':
      return translate('cliLogin.unsupported')
    case 'cli_login_busy':
      return translate('cliLogin.busy')
    case 'cli_login_timeout':
      return translate('cliLogin.timeout')
    case 'cli_login_invalid_response':
      return translate(invalidResponse)
    case 'cli_login_model_update_failed':
      return translate('cliLogin.modelUpdateFailed')
    case 'cli_login_unavailable':
      return translate('cliLogin.unavailable')
    case 'config_changed':
      return translate('cliLogin.configChanged')
    case 'cli_login_failed':
      return translate('cliLogin.failed')
    default:
      return translate('cliLogin.requestFailed')
  }
}
