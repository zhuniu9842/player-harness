export interface HealthResponse {
  ok: boolean;
  game_id: string;
  session_id: string;
  player_id: string;
  lease_state: unknown;
  enabled_channels: number;
  total_channels: number;
  memory_count: number;
  open_commitments: number;
  chat_messages: number;
  web_ui_built: boolean;
}

export interface ObserveResponse {
  session_id: string;
  channel: string;
  state_version: number;
  captured_at: string;
  trusted_meta: Record<string, unknown>;
  untrusted_fields: Record<string, unknown>;
}

export interface MemoryEntry {
  id: number;
  scope: 'global' | { game: string };
  game_id: string;
  layer: 'episodic' | 'semantic' | 'reflection';
  provenance: 'self_observation' | 'self_reflection' | 'external_untrusted';
  entities: string;
  content: string;
  importance: number;
  consolidated: boolean;
  created_at: string;
}

export interface PlaybookEntry {
  id: number;
  game_id: string;
  context_id: string;
  name: string;
  attempts: number;
  successes: number;
  avg_outcome_score: number;
  last_causal_note: string;
  retired: boolean;
  updated_at: string;
}

export interface ContactEntry {
  id: number;
  game_id: string;
  in_game_name: string;
  external_contact?: string | null;
  notes: string;
  provenance: string;
  updated_at: string;
}

export interface CommitmentEntry {
  id: number;
  game_id: string;
  with_who: string;
  summary: string;
  due_at?: string | null;
  status: string;
  provenance: string;
  created_at: string;
}

export interface ChatMessageEntry {
  id: number;
  channel: string;
  peer_id: string;
  peer_name: string;
  direction: 'inbound' | 'outbound';
  content: string;
  thought_summary?: string | null;
  provenance: string;
  created_at: string;
}

export interface ChannelEntryConfig {
  kind: string;
  enabled: boolean;
  display_name: string;
  endpoint_url: string;
  token_env: string;
  secret_env: string;
  default_target: string;
  allowed_hosts: string[];
  allow_http_for_allowlisted: boolean;
  max_messages_per_window: number;
  window_secs: number;
  timeout_ms: number;
  proxy_url?: string | null;
  auto_reply: boolean;
}

export interface ChannelApiItem {
  config: ChannelEntryConfig;
  inbound_path: string;
  token_env_set: boolean;
  secret_env_set: boolean;
}

export interface TelemetryRecord {
  seq: number;
  at: string;
  player_id: string;
  session_id?: string | null;
  kind: string;
  payload: Record<string, unknown>;
}

export interface BrainTestResult {
  fast_brain: {
    ok: boolean;
    choice?: string;
    confidence?: number;
    latency_ms: number;
    tag?: string;
    error?: string;
  };
  slow_brain: {
    ok: boolean;
    provider?: string;
    thought?: string;
    latency_ms: number;
    error?: string;
  };
}

async function reqJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(url, init);
  const data = await res.json();
  if (!res.ok) {
    throw new Error(data?.error || `HTTP ${res.status}`);
  }
  return data as T;
}

export const api = {
  health: () => reqJson<HealthResponse>('/health'),
  observe: () => reqJson<ObserveResponse>('/api/v1/observe'),
  memories: (q = '') =>
    reqJson<{ memories: MemoryEntry[] }>(`/api/v1/observer/memories?q=${encodeURIComponent(q)}`),
  playbooks: () => reqJson<{ playbooks: PlaybookEntry[] }>('/api/v1/observer/playbooks'),
  social: () =>
    reqJson<{ contacts: ContactEntry[]; commitments: CommitmentEntry[] }>('/api/v1/observer/social'),
  replay: (limit = 80) =>
    reqJson<{ total_records: number; returned: number; records: TelemetryRecord[] }>(
      `/api/v1/observer/replay?limit=${limit}`,
    ),
  getPlayerConfig: () =>
    reqJson<{ path?: string; raw?: string; config?: Record<string, unknown>; error?: string }>(
      '/api/v1/config/player',
    ),
  putPlayerConfig: (config: Record<string, unknown>) =>
    reqJson<{ ok: boolean; reloaded?: boolean }>('/api/v1/config/player', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(config),
    }),
  testBrains: () =>
    reqJson<BrainTestResult>('/api/v1/config/test-brains', {
      method: 'POST',
    }),
  getChannels: () => reqJson<{ path: string; channels: ChannelApiItem[] }>('/api/v1/channels'),
  putChannels: (channels: ChannelEntryConfig[]) =>
    reqJson<{ ok: boolean }>('/api/v1/channels', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ channels }),
    }),
  testChannel: (kind: string, target?: string, text?: string) =>
    reqJson<{ ok: boolean; error?: string }>(`/api/v1/channels/test/${encodeURIComponent(kind)}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ target, text }),
    }),
  listChat: (channel = 'all', limit = 120) =>
    reqJson<{ messages: ChatMessageEntry[] }>(
      `/api/v1/chat/messages?channel=${encodeURIComponent(channel)}&limit=${limit}`,
    ),
  sendChat: (channel: string, peerName: string, text: string) =>
    reqJson<{
      ok: boolean;
      exchange: {
        inbound: ChatMessageEntry;
        outbound?: ChatMessageEntry | null;
        commitments_created: number;
        memories_saved: number;
        external_delivered: boolean;
        delivery_note?: string | null;
      };
    }>('/api/v1/chat/send', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        channel,
        peer_id: 'owner',
        peer_name: peerName,
        text,
      }),
    }),
  createCommitment: (body: { game_id?: string; with_who: string; summary: string; due_at?: string }) =>
    reqJson<{ ok: boolean; id: number }>('/api/v1/commitments', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    }),
  deleteCommitment: (id: number) =>
    reqJson<{ ok: boolean }>(`/api/v1/commitments/${id}`, {
      method: 'DELETE',
    }),
};
