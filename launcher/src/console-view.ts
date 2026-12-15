import { icons } from './controls'
import type { LogFilter, StoredLogLine } from './types'

export function filteredLogs(logLines: StoredLogLine[], filter: LogFilter): StoredLogLine[] {
  if (filter === 'all') return logLines
  return logLines.filter(line => line.category === filter)
}

export function logFilterCounts(logLines: StoredLogLine[]): { all: number; game: number; shaders: number } {
  let game = 0
  let shaders = 0
  for (const line of logLines) {
    if (line.category === 'shaders') shaders++
    else game++
  }
  return { all: logLines.length, game, shaders }
}

export function formatPlainLog(line: StoredLogLine): string {
  return `[${line.timestamp}] [${line.source}] ${line.text}\n`
}

function logBadge(line: StoredLogLine): { label: string; level: string } {
  const m = line.text.match(/^\S+\s+(ERROR|WARN|INFO|DEBUG|TRACE)\b/)
  if (m) {
    switch (m[1]) {
      case 'ERROR': return { label: 'ERR', level: 'stderr' }
      case 'WARN': return { label: 'WARN', level: 'warn' }
      case 'INFO': return { label: 'INFO', level: 'stdout' }
      case 'DEBUG': return { label: 'DBG', level: 'stdout' }
      case 'TRACE': return { label: 'TRC', level: 'stdout' }
    }
  }
  const label = line.source === 'stdout' ? 'OUT' : line.source === 'stderr' ? 'ERR' : 'SYS'
  return { label, level: line.source }
}

export function createLogRowElement(line: StoredLogLine): HTMLDivElement {
  const row = document.createElement('div')
  const badge = logBadge(line)
  row.className = 'log-row'
  row.dataset.source = badge.level

  const time = document.createElement('span')
  time.className = 'log-time'
  time.textContent = line.timestamp

  const src = document.createElement('span')
  src.className = 'log-src'
  src.textContent = badge.label

  const msg = document.createElement('span')
  msg.className = 'log-msg'
  msg.textContent = line.text

  row.append(time, src, msg)
  return row
}

export function renderConsole(logLines: StoredLogLine[], logFilter: LogFilter, autoScroll: boolean): string {
  const counts = logFilterCounts(logLines)
  return `
    <div class="console-shell">
      <div class="console-toolbar">
        <div class="pill-bar" role="group" aria-label="Console output filter">
          <button type="button" class="filter-pill" data-log-filter="all" aria-pressed="${logFilter === 'all'}">
            <span>All</span><span class="filter-pill-count" id="log-count-all">${counts.all}</span>
          </button>
          <button type="button" class="filter-pill" data-log-filter="game" aria-pressed="${logFilter === 'game'}">
            <span>Game</span><span class="filter-pill-count" id="log-count-game">${counts.game}</span>
          </button>
          <button type="button" class="filter-pill" data-log-filter="shaders" aria-pressed="${logFilter === 'shaders'}">
            <span>Shaders</span><span class="filter-pill-count" id="log-count-shaders">${counts.shaders}</span>
          </button>
        </div>
        <div class="console-actions">
          <button type="button" class="filter-pill" id="toggle-autoscroll" data-action="toggle-autoscroll" aria-pressed="${autoScroll}">
            <span>Auto-scroll</span>
          </button>
          <button type="button" class="btn sm" id="copy-logs-btn" data-action="copy-logs">${icons.copy}<span>Copy</span></button>
          <button type="button" class="btn sm" id="copy-diagnostics-btn" data-action="copy-diagnostics" title="Build redacted diagnostics report for bug reports">${icons.copy}<span>Diagnostics</span></button>
          <button type="button" class="btn sm" data-action="clear-logs">Clear</button>
          <button type="button" class="btn sm" data-action="open-logs">${icons.folder}<span>Open Logs Folder</span></button>
        </div>
      </div>
      <div class="console-surface">
        <div class="console-output" id="log-console" role="log" aria-label="Process output" tabindex="0"></div>
        <button type="button" class="btn sm primary jump-latest" id="jump-latest" data-action="jump-latest" hidden>Jump to latest</button>
      </div>
    </div>`
}
