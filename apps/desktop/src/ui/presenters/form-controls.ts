const fieldAppearance =
  'w-full rounded-md border border-input control-inset shadow-inset text-sm transition-interactive outline-none placeholder:text-muted-foreground enabled:hover:border-brand/60 aria-invalid:enabled:hover:border-destructive'

const textSelection = 'selection:bg-selected selection:text-foreground'
const focus =
  'focus-visible:border-brand focus-visible:ring-3 focus-visible:ring-ring'
const invalid =
  'aria-invalid:border-destructive aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40'
const disabled = 'disabled:cursor-not-allowed disabled:opacity-50'

export const inputStyles = {
  root: [
    fieldAppearance,
    textSelection,
    'h-7.5 min-w-0 px-2.5 py-1 file:inline-flex file:h-6 file:border-0 file:bg-transparent file:text-sm file:font-medium file:text-foreground disabled:pointer-events-none',
    disabled,
    focus,
    invalid,
  ],
}

export const textareaStyles = {
  root: [
    fieldAppearance,
    'flex field-sizing-content min-h-16 px-2.5 py-1.5',
    focus,
    disabled,
    invalid,
  ],
}

export const nativeSelectStyles = {
  wrapper:
    'group/native-select relative w-full has-[select:disabled]:opacity-50',
  root: [
    fieldAppearance,
    textSelection,
    'h-7.5 min-w-0 cursor-pointer appearance-none px-2.5 py-1 pr-7 enabled:hover:bg-accent disabled:pointer-events-none disabled:cursor-not-allowed data-[size=sm]:h-7 data-[size=sm]:text-xs',
    focus,
    invalid,
  ],
  icon: 'pointer-events-none absolute top-1/2 right-2 size-3.5 -translate-y-1/2 text-muted-foreground select-none',
}

export const switchStyles = {
  root: [
    'peer group/switch inline-flex shrink-0 cursor-pointer items-center rounded-full border-0 p-0.5 transition-interactive outline-none',
    focus,
    disabled,
    'data-[size=default]:h-4.5 data-[size=default]:w-8 data-[size=sm]:h-4 data-[size=sm]:w-7 data-[state=checked]:bg-control-active data-[state=unchecked]:bg-input enabled:hover:ring-2 enabled:hover:ring-ring/60',
  ],
  thumb:
    'pointer-events-none block rounded-full bg-white shadow-thumb ring-0 transition-thumb group-data-[size=default]/switch:size-3.5 group-data-[size=sm]/switch:size-3 group-data-[size=default]/switch:data-[state=checked]:translate-x-3.5 group-data-[size=sm]/switch:data-[state=checked]:translate-x-3 data-[state=unchecked]:translate-x-0',
}

export const checkboxStyles = {
  root: [
    'peer size-4 shrink-0 cursor-pointer rounded-sm border border-input shadow-control transition-interactive outline-none enabled:hover:ring-2 enabled:hover:ring-ring/60',
    focus,
    disabled,
    invalid,
    'data-[state=checked]:border-control-active data-[state=checked]:bg-control-active data-[state=checked]:text-control-foreground dark:bg-input/30 dark:data-[state=checked]:bg-control-active',
  ],
  indicator: 'grid place-content-center text-current transition-none',
  icon: 'size-3.5',
}
