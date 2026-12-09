import type { CliId } from '@/bindings'
import { cn } from '@/lib/utils'

const sizes = { sm: 'size-4.5', md: 'size-7', lg: 'size-9' }

type AgentLogoProps = {
  agent: CliId
  size?: 'sm' | 'md' | 'lg'
}

export function AgentLogo({ agent, size = 'sm' }: AgentLogoProps) {
  return (
    <span
      className={cn(
        'inline-flex shrink-0 items-center justify-center',
        sizes[size],
      )}
      data-size={size}
      aria-hidden="true"
    >
      {agent === 'codex' ? (
        <span className="block size-full">
          <img
            src="/brands/openai-black.svg"
            alt=""
            className="size-full object-contain dark:hidden"
          />
          <img
            src="/brands/openai-white.svg"
            alt=""
            className="hidden size-full object-contain dark:block"
          />
        </span>
      ) : (
        <img
          src={
            agent === 'antigravity'
              ? '/brands/antigravity.svg'
              : agent === 'deepseek'
                ? '/brands/deepseek.svg'
                : agent === 'hermes'
                  ? '/brands/hermes.svg'
                  : agent === 'claude'
                    ? '/brands/claude.svg'
                    : '/brands/zcode.png'
          }
          alt=""
          className="size-full object-contain"
        />
      )}
    </span>
  )
}
