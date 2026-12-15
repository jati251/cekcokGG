import { icons } from './controls'
import type { ModEntry, ModList, ViseItem } from './types'
import { esc } from './utils'

export interface ModsRenderState {
  modList: ModList | null
  modsLoading: boolean
  modsBusy: string | null
  modsError: string | null
  disableNativeMods: boolean
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  if (bytes >= 1024) return `${Math.round(bytes / 1024)} KB`
  return `${bytes} B`
}

function renderModRow(mod: ModEntry, busyKey: string | null, disabledAll: boolean): string {
  const key = `mod:${mod.path}`
  const busy = busyKey === key
  const badges: string[] = []
  if (mod.kind) badges.push(`<span class="chip">${esc(mod.kind.toUpperCase())}</span>`)
  if (mod.viaViceHook) badges.push(`<span class="chip">ViceHook</span>`)
  if (mod.conflict) badges.push(`<span class="chip chip-warn">Conflict</span>`)
  if (mod.shadowed) badges.push(`<span class="chip chip-warn">Shadowed</span>`)
  return `
    <article class="runtime-row" data-status="${mod.enabled && !disabledAll ? 'ok' : 'info'}">
      <div class="runtime-info">
        <div class="runtime-head">
          <span class="dot ${mod.enabled && !disabledAll ? 'ok' : 'hollow'}"></span>
          <strong class="runtime-title">${esc(mod.name)}</strong>
          ${badges.join('')}
          <span class="meta-muted">${esc(formatBytes(mod.size))}</span>
        </div>
        <p class="runtime-detail">${esc(mod.folder)}</p>
      </div>
      <div class="runtime-actions">
        <button
          type="button"
          class="switch"
          role="switch"
          aria-checked="${mod.enabled ? 'true' : 'false'}"
          data-mod-toggle="${esc(mod.path)}"
          data-mod-enabled="${mod.enabled ? '1' : '0'}"
          ${busy ? 'disabled' : ''}
        ></button>
      </div>
    </article>`
}

function renderViseItem(kind: 'plugin' | 'script', item: ViseItem, busyKey: string | null, viseEnabled: boolean): string {
  const key = `vise:${kind}:${item.name}`
  const busy = busyKey === key
  return `
    <article class="runtime-row" data-status="${item.enabled && viseEnabled ? 'ok' : 'info'}">
      <div class="runtime-info">
        <div class="runtime-head">
          <span class="dot ${item.enabled && viseEnabled ? 'ok' : 'hollow'}"></span>
          <strong class="runtime-title">${esc(item.name)}</strong>
          <span class="chip">${kind === 'plugin' ? 'VISE Plugin' : 'VISE Script'}</span>
          ${item.conflict ? '<span class="chip chip-warn">Conflict</span>' : ''}
          <span class="meta-muted">${esc(formatBytes(item.size))}</span>
        </div>
      </div>
      <div class="runtime-actions">
        <button
          type="button"
          class="switch"
          role="switch"
          aria-checked="${item.enabled ? 'true' : 'false'}"
          data-vise-item-kind="${kind}"
          data-vise-item-name="${esc(item.name)}"
          data-vise-item-enabled="${item.enabled ? '1' : '0'}"
          ${busy || !viseEnabled ? 'disabled' : ''}
        ></button>
      </div>
    </article>`
}

export function renderModsView(state: ModsRenderState): string {
  const { modList, modsLoading, modsBusy, modsError, disableNativeMods } = state
  const mods = modList?.mods ?? []
  const vise = modList?.vise ?? null
  const warnings = modList?.warnings ?? []

  return `
    <section class="page-head">
      <div>
        <h2 class="page-title">Mods</h2>
        <p class="page-sub">Manage native .dll / .asi mods and VISE plugins without renaming files manually.</p>
      </div>
      <div class="page-actions">
        <button type="button" class="btn btn-ghost" data-mods-open="default">${icons.folder} Open Mods Folder</button>
        <button type="button" class="btn btn-secondary" data-action="refresh-mods" ${modsLoading ? 'disabled' : ''}>${modsLoading ? 'Scanning…' : 'Rescan'}</button>
      </div>
    </section>

    ${disableNativeMods ? `<div class="banner banner-warn">Native mods are currently disabled in Settings → Advanced (Disable Native Mods).</div>` : ''}
    ${modsError ? `<div class="banner banner-err">${esc(modsError)}</div>` : ''}
    ${warnings.map(w => `<div class="banner banner-warn">${esc(w)}</div>`).join('')}

    <div class="runtime-list">
      ${
        modsLoading && !modList
          ? `<div class="empty-state">Scanning mod folders…</div>`
          : mods.length > 0
            ? mods.map(m => renderModRow(m, modsBusy, disableNativeMods)).join('')
            : `<div class="empty-state">No native mods (.dll / .asi) found. Click <strong>Open Mods Folder</strong> to add mods.</div>`
      }
    </div>

    ${
      vise
        ? `
      <section class="settings-section" style="margin-top: 20px;">
        <div class="runtime-row" data-status="${vise.enabled ? 'ok' : 'info'}">
          <div class="runtime-info">
            <div class="runtime-head">
              <span class="dot ${vise.enabled ? 'ok' : 'hollow'}"></span>
              <strong class="runtime-title">VISE Mod Loader</strong>
              <span class="chip">${vise.plugins.length} plugins · ${vise.scripts.length} scripts</span>
            </div>
            <p class="runtime-detail">${esc(vise.dir)}</p>
          </div>
          <div class="runtime-actions">
            <button type="button" class="btn btn-ghost btn-sm" data-mods-open="vise-plugins">Plugins</button>
            <button type="button" class="btn btn-ghost btn-sm" data-mods-open="vise-scripts">Scripts</button>
            ${
              vise.canToggle
                ? `<button type="button" class="switch" role="switch" aria-checked="${vise.enabled ? 'true' : 'false'}" data-vise-toggle="${vise.enabled ? '1' : '0'}" ${modsBusy === 'vise' ? 'disabled' : ''}></button>`
                : ''
            }
          </div>
        </div>
        <div class="runtime-list" style="margin-top: 8px;">
          ${vise.plugins.map(p => renderViseItem('plugin', p, modsBusy, vise.enabled)).join('')}
          ${vise.scripts.map(s => renderViseItem('script', s, modsBusy, vise.enabled)).join('')}
        </div>
      </section>`
        : ''
    }`
}
