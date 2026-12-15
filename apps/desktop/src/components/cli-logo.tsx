import type { CliId } from '@/bindings'
import { cn } from '@/lib/utils'

const sizes = { sm: 'size-4.5', md: 'size-7', lg: 'size-9' }

const logos: Record<CliId, string> = {
  codex: 'openai.svg',
  antigravity: 'antigravity.svg',
  claude: 'claude.svg',
  zcode: 'zcode.png',
  deepseek: 'deepseek.svg',
  hermes: 'hermes.png',
}

type CliLogoProps = {
  cli: CliId
  size?: 'sm' | 'md' | 'lg'
}

export function CliLogo({ cli, size = 'sm' }: CliLogoProps) {
  return (
    <img
      src={`/brands/cc-switch/${logos[cli]}`}
      alt=""
      className={cn('shrink-0 object-contain', sizes[size])}
      data-size={size}
      aria-hidden="true"
      draggable={false}
    />
  )
}
