import type { Values } from './types'

export const TITLE_CASE: Values = {
  default: 'Auto',
  borderless: 'Borderless',
  windowed: 'Windowed',
  dlss: 'DLSS',
  fsr: 'FSR',
  xess: 'XeSS',
  rcas: 'RCAS',
  cas: 'CAS',
  off: 'Off',
  on: 'On',
  boost: 'Boost',
  hardware: 'Hardware',
  native: 'Native / DLAA (Experimental)',
  quality: 'Quality',
  balanced: 'Balanced',
  performance: 'Perf',
  'ultra quality': 'Ultra Quality (Experimental)',
  'ultra performance': 'Ultra Perf',
  '2x': '2×',
  '3x': '3×',
  '4x': '4×',
  low: 'Low',
  medium: 'Medium',
  high: 'High',
  ultra: 'Ultra',
  full: 'Full',
  'low-end': 'Low-End (Default · Super Diet Potato PC)',
  balanced: 'Balanced (Smooth 60+ FPS)',
  high: 'High (Visual Priority)',
  'ultra-light': 'Low-End (Ultra-Light)',
  'pascal-4gb': 'Low-End (Pascal 4GB)',
  'pc-optimized': 'Balanced (PC-Optimized)',
  handheld: 'Handheld 1080p (MSI Claw / Intel Arc UMA)',
  'series-s': 'Series S',
  'series-x': 'High (Series X)',
}

export function el<T extends HTMLElement = HTMLElement>(id: string): T | null {
  return document.getElementById(id) as T | null
}

const ESC_MAP: Record<string, string> = {
  '&': '&amp;',
  '<': '&lt;',
  '>': '&gt;',
  '"': '&quot;',
  "'": '&#39;',
}

export function esc(value: unknown): string {
  return String(value ?? '').replace(/[&<>"']/g, ch => ESC_MAP[ch])
}

export function baseName(path: string): string {
  const clean = path.replace(/[\\/]+$/, '')
  return clean.split(/[\\/]/).pop() || clean
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1024 ** 3) return (bytes / 1024 ** 3).toFixed(1).replace(/\.0$/, '') + ' GiB'
  if (bytes >= 1024 ** 2) return (bytes / 1024 ** 2).toFixed(1).replace(/\.0$/, '') + ' MiB'
  if (bytes >= 1024) return Math.round(bytes / 1024) + ' KiB'
  return bytes + ' B'
}

export function formatDuration(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000))
  const hours = Math.floor(totalSec / 3600)
  const mins = Math.floor((totalSec % 3600) / 60)
  const secs = totalSec % 60
  const pad = (n: number) => String(n).padStart(2, '0')
  return hours > 0 ? `${pad(hours)}:${pad(mins)}:${pad(secs)}` : `${pad(mins)}:${pad(secs)}`
}

export function formatTimestamp(): string {
  const d = new Date()
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`
}

export function compactGpuName(gpu: string | null | undefined, detected: boolean): string {
  if (!gpu) return detected ? 'No GPU reported' : 'Detecting…'
  return gpu
    .replace(/\bNVIDIA\s+GeForce\s+/i, '')
    .replace(/\bAMD\s+Radeon\s+/i, 'Radeon ')
    .replace(/\bIntel\(R\)\s+/i, 'Intel ')
    .replace(/\(TM\)|\(R\)/g, '')
    .replace(/\s+/g, ' ')
    .trim()
}

export function formatChoiceLabel(value: string): string {
  if (TITLE_CASE[value]) return TITLE_CASE[value]
  if (/^\d+x\d+$/.test(value)) return value.replace('x', '×')
  return value.charAt(0).toUpperCase() + value.slice(1)
}

export const SHARPENING_STEPS = ['off', '0.1', '0.2', '0.3', '0.4', '0.5', '0.6', '0.7', '0.8', '0.9', '1'] as const

export function formatSliderReadout(
  key: string,
  val: string,
): { text: string; isDefault: boolean; index: number; min: number; max: number; pct: number } {
  if (key === 'upscaler_sharpening') {
    if (val === 'default') return { text: 'Auto (0.2)', isDefault: true, index: 2, min: 0, max: 10, pct: 20 }
    if (val === 'off') return { text: 'Off', isDefault: false, index: 0, min: 0, max: 10, pct: 0 }
    const idx = Math.max(0, (SHARPENING_STEPS as readonly string[]).indexOf(val))
    const numeric = Number.parseFloat(val)
    return {
      text: Number.isFinite(numeric) ? numeric.toFixed(1) : val,
      isDefault: false,
      index: idx,
      min: 0,
      max: 10,
      pct: (idx / 10) * 100,
    }
  }
  if (val === 'default') {
    return { text: 'Auto (2.40)', isDefault: true, index: 15, min: 0, max: 30, pct: 50 }
  }
  const num = Number.parseInt(val, 10)
  const clamped = Number.isFinite(num) ? Math.min(30, Math.max(0, num)) : 15
  const gammaVal = (clamped * 0.0533 + 1.6).toFixed(2)
  return {
    text: `${clamped} · ${gammaVal}γ`,
    isDefault: false,
    index: clamped,
    min: 0,
    max: 30,
    pct: (clamped / 30) * 100,
  }
}

const KEY_LABELS: Record<string, string> = {
  Mouse1: 'LMB',
  Mouse2: 'RMB',
  Mouse3: 'MMB',
  Mouse4: 'MB4',
  Mouse5: 'MB5',
  WheelUp: 'Wheel ↑',
  WheelDown: 'Wheel ↓',
  CapsLock: 'Caps',
  Backspace: 'Bksp',
  Left: '←',
  Up: '↑',
  Right: '→',
  Down: '↓',
}

const VK_LABELS: Record<number, string> = {
  0x14: 'Caps',
  0x21: 'PgUp',
  0x22: 'PgDn',
  0x23: 'End',
  0x24: 'Home',
  0x2d: 'Ins',
  0x2e: 'Del',
  0xa0: 'LShift',
  0xa1: 'RShift',
  0xa2: 'LCtrl',
  0xa3: 'RCtrl',
  0xa4: 'LAlt',
  0xa5: 'RAlt',
  0xba: ';',
  0xbb: '=',
  0xbc: ',',
  0xbd: '-',
  0xbe: '.',
  0xbf: '/',
  0xc0: '`',
  0xdb: '[',
  0xdc: '\\',
  0xdd: ']',
  0xde: "'",
}

const DOM_NAMED_KEYS: Record<string, string> = {
  Backspace: 'Backspace',
  Tab: 'Tab',
  Enter: 'Enter',
  NumpadEnter: 'Enter',
  ShiftLeft: 'Shift',
  ShiftRight: 'Shift',
  ControlLeft: 'Ctrl',
  ControlRight: 'Ctrl',
  AltLeft: 'Alt',
  AltRight: 'Alt',
  CapsLock: 'CapsLock',
  Space: 'Space',
  ArrowLeft: 'Left',
  ArrowUp: 'Up',
  ArrowRight: 'Right',
  ArrowDown: 'Down',
}

const DOM_EXTRA_VK: Record<string, number> = {
  PageUp: 0x21,
  PageDown: 0x22,
  End: 0x23,
  Home: 0x24,
  Insert: 0x2d,
  Delete: 0x2e,
  Semicolon: 0xba,
  Equal: 0xbb,
  Comma: 0xbc,
  Minus: 0xbd,
  Period: 0xbe,
  Slash: 0xbf,
  Backquote: 0xc0,
  BracketLeft: 0xdb,
  Backslash: 0xdc,
  BracketRight: 0xdd,
  Quote: 0xde,
}

export function formatKeyLabel(token: string): string {
  if (KEY_LABELS[token]) return KEY_LABELS[token]
  if (/^0x[0-9a-f]{2}$/i.test(token)) {
    const code = Number.parseInt(token.slice(2), 16)
    if (code >= 0x70 && code <= 0x7b) return `F${code - 0x6f}`
    if (code >= 0x60 && code <= 0x69) return `Num${code - 0x60}`
    if (VK_LABELS[code]) return VK_LABELS[code]
  }
  return token
}

export function domKeyToToken(event: KeyboardEvent): string | null {
  const { code, key } = event
  if (/^Key([A-Z])$/.test(code)) return code.slice(3)
  if (/^Digit([0-9])$/.test(code)) return code.slice(5)
  if (key.length === 1 && /^[a-z0-9]$/i.test(key)) return key.toUpperCase()
  if (DOM_NAMED_KEYS[code]) return DOM_NAMED_KEYS[code]
  if (/^F([1-9]|1[0-2])$/.test(code)) return code
  if (/^Numpad([0-9])$/.test(code)) return 'Num' + code.slice(6)
  if (DOM_EXTRA_VK[code] != null) {
    return '0x' + DOM_EXTRA_VK[code].toString(16).toUpperCase().padStart(2, '0')
  }
  return null
}

const MOUSE_BUTTON_TOKENS: Record<number, string> = {
  0: 'Mouse1',
  2: 'Mouse2',
  1: 'Mouse3',
  3: 'Mouse4',
  4: 'Mouse5',
}

export function mouseButtonToToken(button: number): string | null {
  return MOUSE_BUTTON_TOKENS[button] ?? null
}
