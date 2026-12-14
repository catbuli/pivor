import { translate, type MessageKey } from '@/i18n'
import {
  createContext,
  useCallback,
  useContext,
  useRef,
  useState,
  type ReactNode,
} from 'react'

type ToastInput = {
  dedupeKey?: string
  tone: 'success' | 'info' | 'warning' | 'error'
  message: string | (() => string)
  target?: string
  action?: { label: MessageKey; run: () => void }
}

export type Toast = ToastInput & {
  id: number
  count: number
  closing?: boolean
}

const ToastContext = createContext<{
  toasts: Toast[]
  notify: (toast: ToastInput) => void
  dismiss: (id: number) => void
  remove: (id: number) => void
} | null>(null)

export function ToastProvider({ children }: { children: ReactNode }) {
  const [toasts, setToasts] = useState<Toast[]>([])
  const recent = useRef(new Map<string, { time: number; id: number }>())
  const nextId = useRef(0)
  const dismiss = useCallback((id: number) => {
    setToasts((current) =>
      current.map((toast) =>
        toast.id === id ? { ...toast, closing: true } : toast,
      ),
    )
    for (const [message, entry] of recent.current)
      if (entry.id === id) recent.current.delete(message)
  }, [])
  const remove = useCallback((id: number) => {
    setToasts((current) => current.filter((toast) => toast.id !== id))
    for (const [message, entry] of recent.current)
      if (entry.id === id) recent.current.delete(message)
  }, [])
  const notify = useCallback((input: ToastInput) => {
    const time = Date.now()
    for (const [message, entry] of recent.current)
      if (time - entry.time >= 5000) recent.current.delete(message)
    const key =
      input.dedupeKey ??
      (typeof input.message === 'string' ? input.message : input.message())
    const duplicate = recent.current.get(key)
    if (duplicate) {
      duplicate.time = time
      setToasts((current) =>
        current.map((toast) =>
          toast.id === duplicate.id
            ? {
                ...toast,
                target: input.target ?? toast.target,
                action: input.action ?? toast.action,
                count: toast.count + 1,
              }
            : toast,
        ),
      )
      return
    }
    const id = ++nextId.current
    recent.current.set(key, { time, id })
    setToasts((current) => [...current, { ...input, id, count: 1 }].slice(-4))
  }, [])
  return (
    <ToastContext.Provider value={{ toasts, notify, dismiss, remove }}>
      {children}
    </ToastContext.Provider>
  )
}

export function useToastState() {
  const context = useContext(ToastContext)
  if (!context) throw new Error(translate('toast.providerMissing'))
  return context
}

export function useToast() {
  return useToastState().notify
}
