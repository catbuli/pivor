import semver from 'semver'

export function normalizeVersion(version) {
  const normalized = version.trim().replace(/^v/, '')
  if (!isReleaseVersion(normalized)) {
    throw new Error(`Invalid SemVer version: ${version}`)
  }
  return normalized
}

export function isReleaseVersion(version) {
  return (
    typeof version === 'string' &&
    version === version.trim() &&
    !version.startsWith('v') &&
    semver.valid(version) !== null
  )
}
