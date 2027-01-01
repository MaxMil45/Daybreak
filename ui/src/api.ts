import { invoke } from '@tauri-apps/api/core'

export type Workspace = 'real' | 'sample'
export type Evidence = 'Measured' | 'Reported by Windows' | 'Needs another test' | 'Unavailable'
export interface Phase { state: 'armed' | 'asleep' | 'waiting' | 'running' | 'complete' | 'unpaired'; slot?: number }
export interface Capabilities {
  version: string; elevated: boolean; worker_ready: boolean; has_battery: boolean | null; modern_standby: boolean | null; retention_days: number
  file_types: [string, string][]; changes: [string, string][]; testing: boolean; wake_tests: boolean
  armed: { experiment_id: number; handler_name: string; phase: Phase } | null
}
export interface Bar { label: string; text: string; value: number; comparison: boolean }
export interface Finding { evidence: Evidence; value: string; text: string; bars: Bar[]; next_step: string }
export interface Activity { name: string; kind: string; active_percent: number | null; active_ms: number | null; similar_text: string; check: string }
export interface Interval {
  from: string; to: string; hours: number; length: string; state: string; on_ac: boolean | null; start_pct: number | null; end_pct: number | null
  drop_pct: number | null; drop_mwh: number | null; sw_low_power_pct: number | null; hw_low_power_pct: number | null; source: string; entry_reason: string | null; exit_reason: string | null
  activities: Activity[]; gap_before_min: number
}
export interface Probe {
  id: number; handler_id: string; handler_name: string; handler_company: string | null; handler_version: string | null; controlled: boolean; fixture: string
  on_ac: boolean | null; network: string | null; status: string; phase: string | null
  activation_us: number | null; initialization_us: number | null; construction_us: number | null; total_us: number | null; items: number | null; deadline_ms: number
  time: string; outcome: string; since_resume_ms: number | null; resume_verified: boolean; started_utc: number; offset_min: number
}
export interface Morning {
  case_id: number; date: string; window: string; power: string; power_mode: string; length: string; headline: string; summary: string
  sleep: Finding; menu: Finding; comparison: { needed: number; median_pct_per_hour: number | null; mwh_per_hour: number | null; pct_per_hour: number | null }
  excluded_nights: [string, string][]
  excluded_text: string[]; matches: { id: number; date: string; hours: number; pct_per_hour: number; os_differs: boolean }[]
  start_pct: number | null; end_pct: number | null; drop_mwh: number | null; biggest_drop: string | null; intervals: Interval[]; probes: Probe[]
  os_build: string | null; newer_short_sleep: string | null; newer: number | null; older: number | null
}
export interface Entry { case_id: number; date: string; window: string; length: string; power: string; rate: number | null; drop: string | null; tags: string[]; probes: Probe[] }
export interface TrendPoint { case_id: number; resume_utc: number; date: string; rate: number; high_drain: boolean }
export interface Handler {
  id: string; name: string; controlled: boolean; note: string | null; company: string | null; product: string | null; version: string | null
  file_name: string | null; arch: string; registered_for: string[]; unsupported: string | null
}
export interface Pairs { evidence: Evidence; text: string; pairs: { first: Probe; second: Probe; difference: string }[]; excluded: string[] }
export interface Experiment {
  id: number; kind: 'change' | 'resume_pair' | 'night'; changed_text: string; note: string; handler_id: string | null; handler_name: string | null; fixture: string | null
  state: string; reason: string | null; created: string; before: Probe[]; after: Probe[]; result: Pairs | null; baseline: string | null
  nights: { case_id: number; date: string; text: string; comparable: boolean }[]
}
export interface Imported { nights_found: number; added: number; already_known: number; too_old: number; latest_case: number | null; skipped: number; warnings: string[]; modern_standby: boolean | null }

export const api = {
  capabilities: () => invoke<Capabilities>('capabilities'),
  importReport: (bytes: Uint8Array) => invoke<Imported>('import_report', bytes),
  captureReport: () => invoke<Imported | null>('capture_report'),
  morning: (workspace: Workspace, caseId: number | null) => invoke<Morning | null>('morning', { workspace, caseId }),
  history: (workspace: Workspace) => invoke<{ entries: Entry[]; loose: Probe[]; trend: TrendPoint[]; trend_other_pcs: boolean }>('history', { workspace }),
  experiments: (workspace: Workspace) => invoke<Experiment[]>('experiments', { workspace }),
  compareCases: (workspace: Workspace, a: number, b: number) => invoke<{ a: Morning; b: Morning; differences: string[]; text: string }>('compare_cases', { workspace, a, b }),
  compareProbes: (workspace: Workspace, a: number, b: number) => invoke<Pairs>('compare_probes', { workspace, a, b }),
  handlers: (extension: string) => invoke<Handler[]>('list_handlers', { extension }),
  runProbe: (request: { handler_id: string; extension: string; consent: string | null; experiment_id?: number; role?: string }) => invoke<Probe>('run_probe', { request }),
  cancelProbe: () => invoke<void>('cancel_probe'),
  createExperiment: (experiment: Record<string, unknown>) => invoke<number>('create_experiment', { experiment }),
  arm: (handlerId: string, extension: string, consent: string | null) => invoke<number>('arm_wake_test', { handlerId, extension, consent }),
  disarm: () => invoke<void>('disarm_wake_test'),
  deleteCase: (id: number) => invoke<void>('delete_case', { id }),
  deleteProbe: (id: number) => invoke<void>('delete_probe', { id }),
  deleteExperiment: (id: number) => invoke<void>('delete_experiment', { id }),
  clearAll: () => invoke<void>('clear_all'),
  setRetention: (days: number) => invoke<void>('set_retention', { days }),
  exportPreview: (workspace: Workspace, caseId: number, activityNames: boolean) => invoke<string>('export_preview', { workspace, caseId, activityNames }),
  saveExport: (workspace: Workspace, caseId: number, activityNames: boolean) => invoke<boolean>('save_export', { workspace, caseId, activityNames }),
}
