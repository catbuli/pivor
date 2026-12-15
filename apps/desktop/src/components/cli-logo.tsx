import type { CliId } from '@/bindings'
import { cn } from '@/lib/utils'

const sizes = { sm: 'size-4.5', md: 'size-7', lg: 'size-9' }

const logos: Record<CliId, string> = {
  codex: 'codex-color.svg',
  antigravity: 'antigravity-color.svg',
  claude: 'claudecode-color.svg',
  zcode: 'zcode.png',
  deepseek: 'deepseek-color.svg',
  hermes: 'hermes.svg',
}

type CliLogoProps = {
  agent: CliId
  size?: 'sm' | 'md' | 'lg'
}

export function CliLogo({ agent, size = 'sm' }: CliLogoProps) {
  return (
    <span
      className={cn(
        'inline-flex shrink-0 items-center justify-center',
        sizes[size],
      )}
      data-size={size}
      aria-hidden="true"
    >
      <img
        src={`/brands/${logos[agent]}`}
        alt=""
        className={cn(
          'size-full object-contain',
          agent === 'hermes' && 'dark:invert',
        )}
      />
    </span>
  )
}
