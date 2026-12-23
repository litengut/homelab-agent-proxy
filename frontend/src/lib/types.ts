export type ViewMode = "agents" | "all" | "proxy";

export interface StorageStat {
  used_gb: number;
  total_gb: number;
  pct: number;
}

export interface HostInfo {
  name: string;
  ip: string;
  proxmox_ui_url?: string | null;
  t3_environment_id?: string | null;
  t3_lan_port?: number;
  t3_https_url?: string | null;
  allow_release: boolean;
  idle_warn_minutes: number;
  auto_release_idle_minutes: number;
  mgmt_name: string;
  mgmt_ip: string;
  ssh_user: string;
  cpu_pct: number;
  cores: number;
  cpu_model: string;
  loadavg: Array<string | number>;
  uptime: number;
  mem_total_mb: number;
  mem_used_mb: number;
  mem_promised_mb: number;
  mem_avail_for_vms_mb: number;
  mem_reserve_mb: number;
  spare_slots_left: number;
  storage_lvm: StorageStat;
  storage_local: StorageStat;
}

export interface SummaryInfo {
  spares_total: number;
  spares_in_use: number;
  spares_free: number;
  spawned_total: number;
  spawned_running: number;
  spawned_temp: number;
  other_running: number;
  other_stopped: number;
}

export interface SessionInfo {
  user: string;
  remote_ip: string;
  host: string;
  from: string;
  since: string;
}

export interface ProcessInfo {
  name: string;
  cpu: number;
  mem: number;
}

export interface VmActivity {
  reachable: boolean;
  sessions: SessionInfo[];
  tmux: string[];
  work_items: string[];
  processes: ProcessInfo[];
}

export interface T3ThreadInfo {
  id: string;
  title: string;
  provider?: string | null;
  environment_id?: string | null;
  is_running: boolean;
  updated_at?: string | null;
}

export interface GuestView {
  vmid: number;
  type: "VM" | "CT" | "template";
  raw_type: string;
  name: string;
  latin?: string | null;
  status: string;
  ip?: string | null;
  cores: number;
  memory_mb: number;
  mem_used_mb: number;
  maxmem_bytes: number;
  cpu_pct: number;
  disk_gb?: number | null;
  uptime: number;
  tags: string[];
  is_template: boolean;
  is_spare: boolean;
  is_busy: boolean;
  is_agent: boolean;
  is_temp: boolean;
  autostart: boolean;
  protected: boolean;
  has_gpu: boolean;
  gpu_count: number;
  purpose: string;
  since?: string | null;
  claimed_by?: string | null;
  thread_id?: string | null;
  t3_thread?: T3ThreadInfo | null;
  idle_seconds?: number | null;
  is_idle_stale: boolean;
  description: string;
  activity?: VmActivity | null;
}

export interface TunnelStatus {
  service: string;
  loaded: boolean;
  active_state: string;
  sub_state: string;
  active: boolean;
  pid?: number | null;
  since?: string | null;
}

export interface QuotaWindow {
  id: string;
  label: string;
  group?: string | null;
  used_pct: number;
  remaining_pct: number;
  reset_at?: string | null;
  reset_at_unix?: number | null;
  window_minutes?: number | null;
  status: "ok" | "warning" | "critical" | "limit_reached" | string;
  detail?: string | null;
}

export interface CooldownInfo {
  scope: string;
  model_key?: string | null;
  reason: string;
  retry_at?: string | null;
  remaining_seconds?: number | null;
  http_status?: number | null;
}

export interface RecentBucket {
  time: string;
  success: number;
  failed: number;
}

export interface CreditsInfo {
  has_credits: boolean;
  unlimited: boolean;
  balance?: string | null;
}

export interface ExtraUsageInfo {
  is_enabled: boolean;
  monthly_limit?: number | null;
  used_credits?: number | null;
  utilization?: number | null;
  currency?: string | null;
  disabled_reason?: string | null;
}

export interface CredentialView {
  id: string;
  name: string;
  provider: string;
  account: string;
  email?: string | null;
  label?: string | null;
  account_type: string;
  status: string;
  status_message?: string | null;
  disabled: boolean;
  unavailable: boolean;
  success: number;
  failed: number;
  last_refresh?: string | null;
  next_retry_after?: string | null;
  plan_type?: string | null;
  quota_source: string;
  quota_observed_at?: string | null;
  quota_error?: string | null;
  windows: QuotaWindow[];
  cooldowns: CooldownInfo[];
  recent_requests: RecentBucket[];
  credits?: CreditsInfo | null;
  extra_usage?: ExtraUsageInfo | null;
}

export interface CliProxySnapshot {
  enabled: boolean;
  reachable: boolean;
  url: string;
  ct_vmid?: number | null;
  allow_manage: boolean;
  version?: string | null;
  latest_version?: string | null;
  build_date?: string | null;
  models_count?: number | null;
  tunnel: TunnelStatus;
  credentials: CredentialView[];
  updated_at: number;
  quota_updated_at?: number | null;
  error?: string | null;
}

export interface DashboardSnapshot {
  ready: boolean;
  updated_at: number;
  error?: string | null;
  last_error_at?: number;
  host?: HostInfo;
  summary?: SummaryInfo;
  spares?: GuestView[];
  spawned?: GuestView[];
  templates?: GuestView[];
  other?: GuestView[];
  cliproxy?: CliProxySnapshot;
}
