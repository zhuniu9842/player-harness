import { Button, Input, Segmented, toast } from '@lobehub/ui';
import { Trash2 } from 'lucide-react';
import { type FormEvent, useCallback, useEffect, useState } from 'react';

import {
  api,
  type CommitmentEntry,
  type ContactEntry,
  type MemoryEntry,
  type PlaybookEntry,
} from '../api';
import type { Dict } from '../i18n';

interface Props {
  t: Dict;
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

export default function MemoryView({ t }: Props) {
  const [tab, setTab] = useState<'memory' | 'schedule' | 'friends' | 'playbooks'>('memory');
  const [q, setQ] = useState('');
  const [memories, setMemories] = useState<MemoryEntry[]>([]);
  const [commitments, setCommitments] = useState<CommitmentEntry[]>([]);
  const [contacts, setContacts] = useState<ContactEntry[]>([]);
  const [playbooks, setPlaybooks] = useState<PlaybookEntry[]>([]);

  const load = useCallback(async (query: string) => {
    try {
      const [m, s, p] = await Promise.all([api.memories(query), api.social(), api.playbooks()]);
      setMemories(m.memories);
      setCommitments(s.commitments);
      setContacts(s.contacts);
      setPlaybooks(p.playbooks);
    } catch (e) {
      toast.error(String(e));
    }
  }, []);

  useEffect(() => {
    void load('');
  }, [load]);

  const onSearch = (e: FormEvent) => {
    e.preventDefault();
    void load(q);
  };

  return (
    <div className="split-main" style={{ height: '100%' }}>
      <header className="page-topbar">
        <h1 className="page-title">{t.memory.title}</h1>
        <Segmented
          value={tab}
          onChange={(v) => setTab(v as typeof tab)}
          options={[
            { label: t.memory.tabMemory, value: 'memory' },
            { label: t.memory.tabSchedule, value: 'schedule' },
            { label: t.memory.tabFriends, value: 'friends' },
            { label: t.memory.tabPlaybooks, value: 'playbooks' },
          ]}
        />
      </header>

      <div className="scroll-page">
        <div className="page-inner">

        {tab === 'memory' && (
          <>
            <search>
              <form onSubmit={onSearch}>
                <Input
                  name="memory_search"
                  value={q}
                  onChange={(e) => setQ(e.target.value)}
                  placeholder={t.memory.searchPlaceholder}
                />
              </form>
            </search>

            <div className="panel">
              {memories.length === 0 ? (
                <div className="list-row muted">{t.common.empty}</div>
              ) : (
                memories.map((m) => (
                  <div key={m.id} className="list-row" style={{ alignItems: 'flex-start' }}>
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                      <div style={{ fontSize: 14, lineHeight: 1.55 }}>{m.content}</div>
                      <div className="muted">
                        {m.scope === 'global' ? t.memory.global : `${t.memory.local} · ${m.scope.game}`}
                        {m.provenance === 'external_untrusted' ? ` · ${t.memory.external}` : ''}
                      </div>
                    </div>
                    <span className="muted" style={{ whiteSpace: 'nowrap' }}>
                      {new Date(m.created_at).toLocaleDateString()}
                    </span>
                  </div>
                ))
              )}
            </div>
          </>
        )}

        {tab === 'schedule' && (
          <div className="panel">
            {commitments.length === 0 ? (
              <div className="list-row muted">{t.common.empty}</div>
            ) : (
              commitments.map((c) => (
                <div key={c.id} className="list-row">
                  <div>
                    <div style={{ fontSize: 14 }}>{c.summary}</div>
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
                    icon={<Trash2 size={14} />}
                    onClick={async () => {
                      await api.deleteCommitment(c.id);
                      await load(q);
                    }}
                  />
                </div>
              ))
            )}
          </div>
        )}

        {tab === 'friends' && (
          <div className="panel">
            {contacts.length === 0 ? (
              <div className="list-row muted">{t.common.empty}</div>
            ) : (
              contacts.map((ct) => (
                <div key={ct.id} className="list-row">
                  <div>
                    <div style={{ fontSize: 14, fontWeight: 500 }}>{ct.in_game_name}</div>
                    {ct.notes && <div className="muted" style={{ marginTop: 2 }}>{ct.notes}</div>}
                  </div>
                  <span className="muted">{ct.external_contact || ct.game_id}</span>
                </div>
              ))
            )}
          </div>
        )}

        {tab === 'playbooks' && (
          <div className="panel">
            {playbooks.length === 0 ? (
              <div className="list-row muted">{t.common.empty}</div>
            ) : (
              playbooks.map((pb) => {
                const rate = pb.attempts > 0 ? Math.round((pb.successes / pb.attempts) * 100) : 0;
                return (
                  <div key={pb.id} className="list-row">
                    <div>
                      <div style={{ fontSize: 14, fontWeight: 500 }}>{pb.name}</div>
                      {pb.last_causal_note && (
                        <div className="muted" style={{ marginTop: 2 }}>{pb.last_causal_note}</div>
                      )}
                    </div>
                    <span className="muted">
                      {t.memory.winRate} {rate}% ({pb.successes}/{pb.attempts})
                    </span>
                  </div>
                );
              })
            )}
          </div>
        )}
        </div>
      </div>
    </div>
  );
}
