import { Button, CopyButton, Input, InputNumber, Switch, toast } from '@lobehub/ui';
import { ChevronDown, ChevronRight } from 'lucide-react';
import { Fragment, useCallback, useEffect, useState } from 'react';

import { api, type ChannelApiItem, type ChannelEntryConfig } from '../api';
import type { Dict } from '../i18n';

interface Props {
  t: Dict;
  onRefreshHealth: () => void;
}

export default function ChannelsView({ t, onRefreshHealth }: Props) {
  const [items, setItems] = useState<ChannelApiItem[]>([]);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const res = await api.getChannels();
      setItems(res.channels);
    } catch (e) {
      toast.error(String(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  const patch = (kind: string, next: Partial<ChannelEntryConfig>) => {
    setItems((prev) =>
      prev.map((it) => (it.config.kind === kind ? { ...it, config: { ...it.config, ...next } } : it)),
    );
  };

  const saveAll = async (nextItems?: ChannelApiItem[]) => {
    setSaving(true);
    try {
      await api.putChannels((nextItems ?? items).map((i) => i.config));
      toast.success(t.common.saved);
      await load();
      onRefreshHealth();
    } catch (e) {
      toast.error(String(e));
    } finally {
      setSaving(false);
    }
  };

  const sendTest = async (kind: string, target: string) => {
    setTesting(kind);
    try {
      await api.testChannel(kind, target || undefined);
      toast.success(t.common.saved);
    } catch (e) {
      toast.error(String(e));
    } finally {
      setTesting(null);
    }
  };

  const origin = window.location.origin;

  return (
    <div className="split-main" style={{ height: '100%' }}>
      <header className="page-topbar">
        <h1 className="page-title">{t.channels.title}</h1>
        <Button htmlType="button" variant="primary" loading={saving} onClick={() => void saveAll()}>
          {saving ? t.common.saving : t.common.save}
        </Button>
      </header>

      <div className="scroll-page">
        <div className="page-inner">

        <div className="panel">
          {items.map((item) => {
            const c = item.config;
            const isWeb = c.kind === 'web_dm';
            const isOpen = expanded === c.kind;
            const callbackUrl = `${origin}${item.inbound_path}`;

            return (
              <Fragment key={c.kind}>
                <div className="list-row">
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
                    <div style={{ fontSize: 14, fontWeight: 500 }}>{c.display_name}</div>
                    <div className="muted">
                      {isWeb
                        ? t.channels.builtinDesc
                        : c.enabled
                          ? t.common.on
                          : t.common.off}
                      {!isWeb && c.token_env && item.token_env_set ? ` · ${t.channels.envReady}` : ''}
                    </div>
                  </div>

                  <div style={{ display: 'flex', alignItems: 'center', gap: 12 }}>
                    {!isWeb && (
                      <Button
                        htmlType="button"
                        variant="ghost"
                        size="small"
                        onClick={() => setExpanded(isOpen ? null : c.kind)}
                        icon={isOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                      >
                        {t.common.configure}
                      </Button>
                    )}
                    <Switch
                      checked={c.enabled}
                      aria-label={c.display_name}
                      onChange={(checked) => {
                        const updated = items.map((it) =>
                          it.config.kind === c.kind
                            ? { ...it, config: { ...it.config, enabled: checked } }
                            : it,
                        );
                        setItems(updated);
                        if (checked && !isWeb) setExpanded(c.kind);
                      }}
                    />
                  </div>
                </div>

                {!isWeb && isOpen && (
                  <div
                    style={{
                      padding: '16px 20px 20px',
                      borderBottom: '1px solid var(--lobe-color-border-secondary)',
                      background: 'var(--lobe-color-fill-quaternary)',
                      display: 'flex',
                      flexDirection: 'column',
                      gap: 14,
                    }}
                  >
                    <div className="field">
                      <label>{t.channels.callbackUrl}</label>
                      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
                        <Input value={callbackUrl} readOnly className="mono" style={{ flex: 1 }} />
                        <CopyButton content={callbackUrl} />
                      </div>
                    </div>

                    <div className="form-grid">
                      <div className="field">
                        <label htmlFor={`ep-${c.kind}`}>{t.channels.endpointUrl}</label>
                        <Input
                          id={`ep-${c.kind}`}
                          value={c.endpoint_url}
                          onChange={(e) => patch(c.kind, { endpoint_url: e.target.value })}
                          placeholder="https://..."
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                        />
                      </div>
                      <div className="field">
                        <label htmlFor={`tgt-${c.kind}`}>{t.channels.defaultTarget}</label>
                        <Input
                          id={`tgt-${c.kind}`}
                          value={c.default_target}
                          onChange={(e) => patch(c.kind, { default_target: e.target.value })}
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                        />
                      </div>
                      <div className="field">
                        <label htmlFor={`tok-${c.kind}`}>{t.channels.tokenEnv}</label>
                        <Input
                          id={`tok-${c.kind}`}
                          value={c.token_env}
                          onChange={(e) => patch(c.kind, { token_env: e.target.value })}
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                        />
                      </div>
                      <div className="field">
                        <label htmlFor={`sec-${c.kind}`}>{t.channels.secretEnv}</label>
                        <Input
                          id={`sec-${c.kind}`}
                          value={c.secret_env}
                          onChange={(e) => patch(c.kind, { secret_env: e.target.value })}
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                        />
                      </div>
                    </div>

                    <details>
                      <summary className="muted" style={{ cursor: 'pointer', userSelect: 'none' }}>
                        {t.common.advanced}
                      </summary>
                      <div className="form-grid" style={{ marginTop: 12 }}>
                        <div className="field">
                          <label htmlFor={`hosts-${c.kind}`}>{t.channels.allowedHosts}</label>
                          <Input
                            id={`hosts-${c.kind}`}
                            value={c.allowed_hosts.join(', ')}
                            onChange={(e) =>
                              patch(c.kind, {
                                allowed_hosts: e.target.value
                                  .split(',')
                                  .map((s) => s.trim())
                                  .filter(Boolean),
                              })
                            }
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor={`rate-${c.kind}`}>{t.channels.rateLimit}</label>
                          <InputNumber
                            id={`rate-${c.kind}`}
                            min={1}
                            max={300}
                            value={c.max_messages_per_window}
                            onChange={(v) => patch(c.kind, { max_messages_per_window: Number(v) || 20 })}
                            style={{ width: '100%' }}
                          />
                        </div>
                      </div>
                      <div style={{ display: 'flex', gap: 20, marginTop: 12, flexWrap: 'wrap' }}>
                        <label style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 13 }}>
                          <Switch
                            size="small"
                            checked={c.auto_reply}
                            onChange={(v) => patch(c.kind, { auto_reply: v })}
                          />
                          {t.channels.autoReply}
                        </label>
                        <label style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 13 }}>
                          <Switch
                            size="small"
                            checked={c.allow_http_for_allowlisted}
                            onChange={(v) => patch(c.kind, { allow_http_for_allowlisted: v })}
                          />
                          {t.channels.allowHttp}
                        </label>
                      </div>
                    </details>

                    <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
                      <Button
                        htmlType="button"
                        variant="outline"
                        size="small"
                        loading={testing === c.kind}
                        disabled={!c.enabled}
                        onClick={() => void sendTest(c.kind, c.default_target)}
                      >
                        {t.channels.testPing}
                      </Button>
                    </div>
                  </div>
                )}
              </Fragment>
            );
          })}
        </div>
        </div>
      </div>
    </div>
  );
}
