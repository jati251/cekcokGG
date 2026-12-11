import { icons } from './controls'
import { LAUNCHER_LANGUAGES, t } from './i18n'
import {
  CORE_TOKEN_KEYS,
  detectActivePreset,
  getPreset,
  hasCustomTokenOverrides,
  PALETTE_PRESETS,
  resolveEffectiveTokens,
  THEME_TOKENS,
} from './palette'
import type { Config, Theme } from './types'
import { renderUiScaleControl } from './ui-scale'
import { el, esc } from './utils'

export function renderAppearanceSection(config: Config, paletteOpen: boolean): string {
  const active = detectActivePreset(config.theme)
  const custom = hasCustomTokenOverrides(config.theme)
  const preset = getPreset(active)
  const resolved = resolveEffectiveTokens(config.theme)
  const chips = PALETTE_PRESETS.map(p => {
    const pressed = p.id === active && !custom
    return `<button type="button" class="theme-chip" data-preset="${p.id}" aria-pressed="${pressed}" title="${esc(p.tagline)}">
      <span class="theme-chip-dots" aria-hidden="true">
        <span style="background:${p.tokens.bg}"></span>
        <span style="background:${p.tokens.surface}"></span>
        <span style="background:${p.tokens.accent}"></span>
      </span>
      <span>${esc(p.name)}</span>
    </button>`
  }).join('')

  const currentLang = config.language ?? 'en'
  const langSelectHtml = `
    <div class="select-wrap">
      <select id="launcher-language" class="select-native" data-launcher-language="1">
        ${LAUNCHER_LANGUAGES.map(([code, label]) => `<option value="${esc(code)}"${currentLang === code ? ' selected' : ''}>${esc(label)}</option>`).join('')}
      </select>
      <span class="select-chevron">${icons.chevron}</span>
    </div>`

  return `
    <div class="adv-section">
      <h3 class="adv-section-title">${esc(t('Appearance & Language'))}</h3>
      <div class="flat-rows">
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <label class="setting-label" for="launcher-language">${esc(t('Launcher Language'))}</label>
            </div>
            <p class="setting-desc">${esc(t('Changes the language of the cekcokGG launcher interface.'))}</p>
          </div>
          <div class="setting-control-cell wide">${langSelectHtml}</div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('Interface size'))}</span>
            </div>
            <p class="setting-desc">${esc(t('Auto grows the launcher with its window, so a maximized window on a big screen gets bigger text and controls.'))}</p>
          </div>
          <div class="setting-control-cell">${renderUiScaleControl()}</div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('Color Theme'))}</span>
            </div>
            <p class="setting-desc">${esc(t('Applies to the cekcokGG launcher and all in-game overlays (F9 performance HUD, F10 menu, pipeline progress). Default: cekcokGG.'))}</p>
          </div>
          <div class="setting-control-cell">
            <div class="theme-presets-inline">${chips}</div>
          </div>
        </div>
        <div class="setting-row">
          <div class="setting-info">
            <div class="setting-label-row">
              <span class="setting-label">${esc(t('Palette Studio'))}</span>
            </div>
            <p class="setting-desc">${esc(t('Fine-tune individual background, surface, text, and accent colors for both launcher and overlays.'))}</p>
          </div>
          <div class="setting-control-cell">
            <button type="button" class="palette-trigger" id="palette-trigger"
              data-action="open-palette" aria-haspopup="dialog" aria-expanded="${paletteOpen}" aria-controls="palette-drawer">
              <span class="swatch-trio" id="palette-trigger-swatches" aria-hidden="true">
                ${[resolved.bg, resolved.surface, resolved.accent].map(c => `<span class="swatch-dot" style="background:${c}"></span>`).join('')}
              </span>
              <span id="palette-trigger-name">${esc(custom ? `${preset.name} (Custom)` : preset.name)}</span>
            </button>
          </div>
        </div>
      </div>
    </div>`
}

export function drawPaletteDrawer(theme: Theme, tokensOpen: boolean): void {
  const body = el('palette-drawer-body')
  const resetBtn = el<HTMLButtonElement>('palette-reset-btn')
  if (!body) return

  const activePreset = detectActivePreset(theme)
  const custom = hasCustomTokenOverrides(theme)
  const resolved = resolveEffectiveTokens(theme)

  const presetsHtml = PALETTE_PRESETS.map(preset => {
    const isPressed = preset.id === activePreset && !custom
    return `
      <button type="button" class="preset-card" data-preset="${preset.id}" aria-pressed="${isPressed}">
        <span class="preset-card-left">
          <span class="preset-chip" aria-hidden="true">
            <span style="background:${preset.tokens.bg}"></span>
            <span style="background:${preset.tokens.surface}"></span>
            <span style="background:${preset.tokens.accent}"></span>
          </span>
          <span>
            <span class="preset-name">${esc(preset.name)}</span><br>
            <span class="preset-tagline">${esc(preset.tagline)}</span>
          </span>
        </span>
        <span class="preset-check">${icons.check}</span>
      </button>`
  }).join('')

  const coreHtml = CORE_TOKEN_KEYS.map(key => {
    const meta = THEME_TOKENS.find(t => t.key === key)!
    const val = resolved[key]
    return `
      <div class="swatch-field">
        <span class="swatch-field-label">${esc(meta.label)}</span>
        <div class="swatch-input-row">
          <input type="color" class="swatch-picker" data-swatch-picker="${key}" value="${val}" aria-label="${esc(meta.label)} color picker">
          <input type="text" class="swatch-hex" data-swatch-hex="${key}" value="${val}" maxlength="7" spellcheck="false" aria-label="${esc(meta.label)} hex">
        </div>
      </div>`
  }).join('')

  const allTokensHtml = THEME_TOKENS.map(meta => {
    const val = resolved[meta.key]
    return `
      <div class="token-row">
        <span class="token-row-label" title="--${meta.key}">${esc(meta.label)}</span>
        <input type="color" class="swatch-picker" data-swatch-picker="${meta.key}" value="${val}" aria-label="${esc(meta.label)} picker">
        <input type="text" class="swatch-hex" data-swatch-hex="${meta.key}" value="${val}" maxlength="7" spellcheck="false" aria-label="${esc(meta.label)} hex">
      </div>`
  }).join('')

  body.innerHTML = `
    <div>
      <div class="drawer-section-label">Color Presets</div>
      <div class="preset-list">${presetsHtml}</div>
    </div>
    <div>
      <div class="drawer-section-label">Quick Swatches</div>
      <div class="swatch-grid">${coreHtml}</div>
    </div>
    <details class="tokens-disclosure" id="palette-tokens-disclosure"${tokensOpen ? ' open' : ''}>
      <summary>
        <span>All 14 CSS Tokens</span>
        <span class="chevron">${icons.chevron}</span>
      </summary>
      <div class="token-list">${allTokensHtml}</div>
    </details>`

  if (resetBtn) {
    resetBtn.textContent = custom ? 'Reset Overrides' : 'Reset Default'
    resetBtn.disabled = !custom && activePreset === 'cekcok'
  }
}
