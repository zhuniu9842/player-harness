import {
  AgentAvatar,
  Button,
  Input,
  Markdown,
  Text,
  TextArea,
  toast,
} from '@lobehub/ui';
import { ArrowUp, Plus, Trash2 } from 'lucide-react';
import { type FormEvent, type KeyboardEvent, useCallback, useEffect, useRef, useState } from 'react';

import { api, type ChatMessageEntry, type CommitmentEntry, type HealthResponse } from '../api';
import type { Dict } from '../i18n';

interface Props {
  t: Dict;
  health: HealthResponse | null;
  onRefreshHealth: () => void;
}

function formatDue(raw?: string): string {
  if (!raw) return '';
  const d = new Date(raw);
  if (Number.isNaN(d.getTime())) return raw;
  return d.toLocaleString(undefined, {
    month: 'numeric',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
}

export default function ChatView({ t, health, onRefreshHealth }: Props) {
  const [channel, setChannel] = useState('web_dm');
  const [messages, setMessages] = useState<ChatMessageEntry[]>([]);
  const [commitments, setCommitments] = useState<CommitmentEntry[]>([]);
  const [draft, setDraft] = useState('');
  const [sending, setSending] = useState(false);

  const [addingPlan, setAddingPlan] = useState(false);
  const [withWho, setWithWho] = useState('');
  const [summary, setSummary] = useState('');
  const [dueAt, setDueAt] = useState('');

  const endRef = useRef<HTMLDivElement | null>(null);
  const playerId = health?.player_id || 'ai_player_01';

  const threads = [
    { id: 'web_dm', label: t.chat.webDm },
    { id: 'telegram', label: 'Telegram' },
    { id: 'discord', label: 'Discord' },
    { id: 'feishu', label: 'Feishu' },
    { id: 'dingtalk', label: 'DingTalk' },
    { id: 'wecom', label: 'WeCom' },
    { id: 'slack', label: 'Slack' },
    { id: 'qq_onebot', label: 'QQ' },
    { id: 'generic_webhook', label: 'Webhook' },
  ];

  const load = useCallback(async () => {
    try {
      const [cRes, sRes] = await Promise.all([api.listChat(channel, 120), api.social()]);
      setMessages(cRes.messages);
      setCommitments(sRes.commitments);
    } catch {
      // Quietly ignore transient polls
    }
  }, [channel]);

  useEffect(() => {
    void load();
    const id = window.setInterval(() => void load(), 4000);
    return () => window.clearInterval(id);
  }, [load]);

  useEffect(() => {
    endRef.current?.scrollIntoView({ behavior: 'smooth' });
  }, [messages.length]);

  const send = async () => {
    const text = draft.trim();
    if (!text || sending) return;
    setSending(true);
    setDraft('');
    try {
      await api.sendChat(channel, 'Me', text);
      await load();
      onRefreshHealth();
    } catch (e) {
      toast.error(String(e));
      setDraft(text);
    } finally {
      setSending(false);
    }
  };

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key === 'Enter' && !e.shiftKey && !e.nativeEvent.isComposing) {
      e.preventDefault();
      void send();
    }
  };

  const submitPlan = async (e: FormEvent) => {
    e.preventDefault();
    if (!summary.trim()) return;
    try {
      await api.createCommitment({
        with_who: withWho.trim() || 'Me',
        summary: summary.trim(),
        due_at: dueAt.trim() || undefined,
      });
      setSummary('');
      setWithWho('');
      setDueAt('');
      setAddingPlan(false);
      await load();
      onRefreshHealth();
    } catch (err) {
      toast.error(String(err));
    }
  };

  const activeThreadLabel = threads.find((x) => x.id === channel)?.label || channel;

  return (
    <div className="chat-shell">
      {/* Left Thread List */}
      <aside className="chat-list-col">
        <div className="chat-list-head">{t.chat.channels}</div>
        {threads.map((item) => (
          <button
            key={item.id}
            type="button"
            className={`thread-btn ${channel === item.id ? 'active' : ''}`}
            onClick={() => setChannel(item.id)}
          >
            <span>{item.label}</span>
          </button>
        ))}
      </aside>

      {/* Center Clean Conversation */}
      <section className="chat-center">
        <header className="chat-topbar">
          <div style={{ display: 'flex', alignItems: 'center', gap: 10 }}>
            <Text style={{ fontWeight: 600, fontSize: 15 }}>{playerId}</Text>
            <span className="muted">{activeThreadLabel}</span>
          </div>
          <span className="muted">{health?.ok ? t.common.online : t.common.offline}</span>
        </header>

        <div className="chat-messages">
          {messages.length === 0 ? (
            <div style={{ margin: 'auto', textAlign: 'center' }} className="muted">
              {t.chat.empty}
            </div>
          ) : (
            messages.map((m) => (
              <div key={m.id} className={`msg-row ${m.direction}`}>
                {m.direction === 'outbound' && (
                  <AgentAvatar shape="lobot" color="ink" size={30} name={playerId} />
                )}
                <div className="msg-bubble">
                  <Markdown>{m.content}</Markdown>
                  {m.thought_summary && (
                    <details className="msg-thought">
                      <summary>{t.chat.thinking}</summary>
                      <div style={{ marginTop: 6 }}>{m.thought_summary}</div>
                    </details>
                  )}
                </div>
              </div>
            ))
          )}
          <div ref={endRef} />
        </div>

        <div className="chat-composer-wrap">
          <form
            className="chat-composer"
            onSubmit={(e) => {
              e.preventDefault();
              void send();
            }}
          >
            <TextArea
              name="chat_message"
              variant="borderless"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onKeyDown={onKeyDown}
              placeholder={t.chat.placeholder}
              autoSize={{ minRows: 1, maxRows: 5 }}
              style={{ flex: 1, padding: '4px 0' }}
            />
            <Button
              htmlType="submit"
              variant="primary"
              size="small"
              loading={sending}
              disabled={!draft.trim()}
              aria-label={t.chat.send}
              icon={<ArrowUp size={15} />}
            />
          </form>
        </div>
      </section>

      {/* Right Quiet Companion Info & Plans */}
      <aside className="chat-aside">
        <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
          <AgentAvatar
            animated
            state={sending ? 'thinking' : 'idle'}
            shape="lobot"
            color="ink"
            size={42}
            name={playerId}
          />
          <div>
            <div style={{ fontWeight: 600, fontSize: 14 }}>{playerId}</div>
            <div className="muted">
              {health?.ok ? t.common.online : t.common.offline}
              {health?.game_id ? ` · ${health.game_id}` : ''}
            </div>
          </div>
        </div>

        <div style={{ borderTop: '1px solid var(--lobe-color-border-secondary)', paddingTop: 16 }}>
          <div
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              marginBottom: 10,
            }}
          >
            <span className="section-title" style={{ margin: 0 }}>
              {t.chat.schedule}
            </span>
            <Button
              htmlType="button"
              variant="ghost"
              size="small"
              aria-label={t.chat.newSchedule}
              icon={<Plus size={14} />}
              onClick={() => setAddingPlan((v) => !v)}
            />
          </div>

          {addingPlan && (
            <form
              onSubmit={submitPlan}
              style={{ display: 'flex', flexDirection: 'column', gap: 8, marginBottom: 12 }}
            >
              <Input
                name="summary"
                value={summary}
                onChange={(e) => setSummary(e.target.value)}
                placeholder={t.chat.summaryPlaceholder}
                required
              />
              <Input
                name="with_who"
                value={withWho}
                onChange={(e) => setWithWho(e.target.value)}
                placeholder={t.chat.whoPlaceholder}
              />
              <Input
                name="due_at"
                value={dueAt}
                onChange={(e) => setDueAt(e.target.value)}
                placeholder={t.chat.timePlaceholder}
                autoCorrect="off"
                autoCapitalize="none"
                spellCheck={false}
              />
              <div style={{ display: 'flex', gap: 6, justifyContent: 'flex-end' }}>
                <Button htmlType="button" variant="ghost" size="small" onClick={() => setAddingPlan(false)}>
                  {t.common.cancel}
                </Button>
                <Button htmlType="submit" variant="primary" size="small">
                  {t.common.add}
                </Button>
              </div>
            </form>
          )}

          {commitments.length === 0 ? (
            <div className="muted">{t.chat.noSchedule}</div>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              {commitments.map((c) => (
                <div
                  key={c.id}
                  style={{
                    display: 'flex',
                    justifyContent: 'space-between',
                    alignItems: 'flex-start',
                    gap: 8,
                    paddingBottom: 10,
                    borderBottom: '1px solid var(--lobe-color-border-secondary)',
                  }}
                >
                  <div>
                    <div style={{ fontSize: 13.5, lineHeight: 1.45 }}>{c.summary}</div>
                    <div className="muted" style={{ marginTop: 2 }}>
                      {c.with_who}
                      {c.due_at ? ` · ${formatDue(c.due_at)}` : ''}
                    </div>
                  </div>
                  <Button
                    htmlType="button"
                    variant="ghost"
                    size="small"
                    aria-label={t.common.delete}
                    icon={<Trash2 size={13} />}
                    onClick={async () => {
                      await api.deleteCommitment(c.id);
                      await load();
                      onRefreshHealth();
                    }}
                  />
                </div>
              ))}
            </div>
          )}
        </div>
      </aside>
    </div>
  );
}
