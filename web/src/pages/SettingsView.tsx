import { Button, Input, InputNumber, Select, TextArea, toast } from '@lobehub/ui';
import { type FormEvent, useCallback, useEffect, useState } from 'react';

import {
  api,
  type BrainTestResult,
  type ObserveResponse,
  type TelemetryRecord,
} from '../api';
import type { Dict } from '../i18n';

interface Props {
  t: Dict;
}

type AnyObj = Record<string, unknown>;

function readArg(args: string[], flag: string): string {
  const i = args.indexOf(flag);
  return i >= 0 && i + 1 < args.length ? args[i + 1] : '';
}

function writeArg(args: string[], flag: string, val: string): string[] {
  const next = [...args];
  const i = next.indexOf(flag);
  if (!val.trim()) {
    if (i >= 0) next.splice(i, i + 1 < next.length ? 2 : 1);
    return next;
  }
  if (i >= 0 && i + 1 < next.length) next[i + 1] = val;
  else next.push(flag, val);
  return next;
}

export default function SettingsView({ t }: Props) {
  const [section, setSection] = useState<'model' | 'network' | 'developer'>('model');
  const [cfg, setCfg] = useState<AnyObj>({});
  const [jsonText, setJsonText] = useState('{}');
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testRes, setTestRes] = useState<BrainTestResult | null>(null);

  const [obs, setObs] = useState<ObserveResponse | null>(null);
  const [logs, setLogs] = useState<TelemetryRecord[]>([]);

  const load = useCallback(async () => {
    try {
      const res = await api.getPlayerConfig();
      const obj = (res.config && typeof res.config === 'object' ? res.config : {}) as AnyObj;
      setCfg(obj);
      setJsonText(JSON.stringify(obj, null, 2));
    } catch (e) {
      toast.error(String(e));
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  useEffect(() => {
    if (section !== 'developer') return;
    void Promise.all([api.observe(), api.replay(30)])
      .then(([o, r]) => {
        setObs(o);
        setLogs(r.records.slice().reverse());
      })
      .catch(() => {});
  }, [section]);

  const slow = (cfg.slow_brain as AnyObj) || { kind: 'cli_subprocess' };
  const fast = (cfg.decision_brain as AnyObj) || { kind: 'disabled' };
  const stall = (cfg.stall_guard as AnyObj) || {};
  const risk = (cfg.risk_governor as AnyObj) || {};
  const slowKind = String(slow.kind || 'cli_subprocess');
  const fastKind = String(fast.kind || 'disabled');
  const cliArgs: string[] = Array.isArray(slow.args) ? slow.args.map(String) : [];

  const patchRoot = (p: AnyObj) => {
    setCfg((prev) => {
      const next = { ...prev, ...p };
      setJsonText(JSON.stringify(next, null, 2));
      return next;
    });
  };
  const patchSlow = (p: AnyObj) => patchRoot({ slow_brain: { ...slow, ...p } });
  const patchFast = (p: AnyObj) => patchRoot({ decision_brain: { ...fast, ...p } });
  const patchStall = (p: AnyObj) => patchRoot({ stall_guard: { ...stall, ...p } });
  const patchRisk = (p: AnyObj) => patchRoot({ risk_governor: { ...risk, ...p } });

  const save = async (e: FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await api.putPlayerConfig(cfg);
      toast.success(t.common.saved);
    } catch (err) {
      toast.error(String(err));
    } finally {
      setSaving(false);
    }
  };

  const runTest = async () => {
    setTesting(true);
    try {
      const res = await api.testBrains();
      setTestRes(res);
    } catch (err) {
      toast.error(String(err));
    } finally {
      setTesting(false);
    }
  };

  const sectionTitle =
    section === 'model'
      ? t.settings.tabModel
      : section === 'network'
        ? t.settings.tabNetwork
        : t.settings.tabDeveloper;

  return (
    <div className="split-shell">
      {/* Docked Left Settings Nav — matches ChatView left sidebar pixel-for-pixel */}
      <aside className="chat-list-col">
        <div className="chat-list-head">{t.settings.title}</div>
        {(
          [
            ['model', t.settings.tabModel],
            ['network', t.settings.tabNetwork],
            ['developer', t.settings.tabDeveloper],
          ] as const
        ).map(([k, label]) => (
          <button
            key={k}
            type="button"
            className={`thread-btn ${section === k ? 'active' : ''}`}
            onClick={() => setSection(k)}
          >
            <span>{label}</span>
          </button>
        ))}
      </aside>

      {/* Right Scrollable Settings Content with Unified 54px Topbar */}
      <section className="split-main">
        <header className="page-topbar">
          <h1 className="page-title">{sectionTitle}</h1>
          <div style={{ display: 'flex', gap: 8 }}>
            <Button htmlType="button" variant="outline" loading={testing} onClick={runTest}>
              {testing ? t.common.testing : t.settings.testConnection}
            </Button>
            <Button
              htmlType="button"
              variant="primary"
              loading={saving}
              onClick={(e) => void save(e as unknown as FormEvent)}
            >
              {saving ? t.common.saving : t.common.save}
            </Button>
          </div>
        </header>

        <div className="scroll-page">
          <div className="page-inner">
            {testRes && (
              <div className="panel" role="status" aria-live="polite">
                <div className="list-row">
                  <span>{t.settings.fastLabel}</span>
                  <span className="muted mono">
                    {testRes.fast_brain.ok
                      ? `${testRes.fast_brain.latency_ms} ms · ${testRes.fast_brain.choice}`
                      : testRes.fast_brain.error}
                  </span>
                </div>
                <div className="list-row">
                  <span>{t.settings.slowLabel}</span>
                  <span className="muted mono">
                    {testRes.slow_brain.ok
                      ? `${testRes.slow_brain.latency_ms} ms · ${testRes.slow_brain.provider}`
                      : testRes.slow_brain.error}
                  </span>
                </div>
              </div>
            )}

            <form
              onSubmit={save}
              style={{ display: 'flex', flexDirection: 'column', gap: 20, minWidth: 0, width: '100%' }}
            >
            {section === 'model' && (
              <>
                <div className="panel" style={{ padding: 18 }}>
                  <h2 className="section-title">{t.settings.mainModel}</h2>
                  <div className="form-grid">
                    <div className="field">
                      <label htmlFor="s-kind">{t.settings.providerType}</label>
                      <Select
                        id="s-kind"
                        value={slowKind}
                        onChange={(v) => patchSlow({ kind: String(v) })}
                        options={[
                          { label: t.settings.cliRunner, value: 'cli_subprocess' },
                          { label: t.settings.openaiApi, value: 'openai_compat' },
                          { label: t.settings.mockMode, value: 'mock' },
                        ]}
                      />
                    </div>

                    {slowKind === 'cli_subprocess' && (
                      <>
                        <div className="field">
                          <label htmlFor="s-model">{t.settings.modelId}</label>
                          <Input
                            id="s-model"
                            value={readArg(cliArgs, '--model')}
                            onChange={(e) =>
                              patchSlow({ args: writeArg(cliArgs, '--model', e.target.value) })
                            }
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="s-effort">{t.settings.effort}</label>
                          <Select
                            id="s-effort"
                            value={readArg(cliArgs, '--thinking') || 'low'}
                            onChange={(v) =>
                              patchSlow({ args: writeArg(cliArgs, '--thinking', String(v)) })
                            }
                            options={[
                              { label: 'minimal', value: 'minimal' },
                              { label: 'low', value: 'low' },
                              { label: 'medium', value: 'medium' },
                              { label: 'high', value: 'high' },
                            ]}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="s-cmd">{t.settings.command}</label>
                          <Input
                            id="s-cmd"
                            value={String(slow.command || '')}
                            onChange={(e) => patchSlow({ command: e.target.value })}
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                          />
                        </div>
                      </>
                    )}

                    {slowKind === 'openai_compat' && (
                      <>
                        <div className="field">
                          <label htmlFor="o-model">{t.settings.modelId}</label>
                          <Input
                            id="o-model"
                            value={String(slow.model || '')}
                            onChange={(e) => patchSlow({ model: e.target.value })}
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="o-ep">{t.settings.endpoint}</label>
                          <Input
                            id="o-ep"
                            value={String(slow.endpoint_url || '')}
                            onChange={(e) => patchSlow({ endpoint_url: e.target.value })}
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="o-key">{t.settings.apiKeyEnv}</label>
                          <Input
                            id="o-key"
                            value={String(slow.api_key_env || '')}
                            onChange={(e) => patchSlow({ api_key_env: e.target.value })}
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                          />
                        </div>
                      </>
                    )}
                  </div>
                </div>

                <div className="panel" style={{ padding: 18 }}>
                  <h2 className="section-title">{t.settings.fastModel}</h2>
                  <div className="form-grid">
                    <div className="field">
                      <label htmlFor="f-kind">{t.settings.providerType}</label>
                      <Select
                        id="f-kind"
                        value={fastKind}
                        onChange={(v) => patchFast({ kind: String(v) })}
                        options={[
                          { label: t.settings.httpDecisions, value: 'http_decisions' },
                          { label: t.settings.disabled, value: 'disabled' },
                        ]}
                      />
                    </div>
                    {fastKind === 'http_decisions' && (
                      <>
                        <div className="field">
                          <label htmlFor="f-model">{t.settings.modelId}</label>
                          <Input
                            id="f-model"
                            value={String(fast.model || '')}
                            onChange={(e) => patchFast({ model: e.target.value })}
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="f-ep">{t.settings.endpoint}</label>
                          <Input
                            id="f-ep"
                            value={String(fast.endpoint_url || '')}
                            onChange={(e) => patchFast({ endpoint_url: e.target.value })}
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="f-key">{t.settings.apiKeyEnv}</label>
                          <Input
                            id="f-key"
                            value={String(fast.api_key_env || '')}
                            onChange={(e) => patchFast({ api_key_env: e.target.value })}
                            autoCorrect="off"
                            autoCapitalize="none"
                            spellCheck={false}
                          />
                        </div>
                      </>
                    )}
                  </div>
                </div>
              </>
            )}

            {section === 'network' && (
              <div className="panel" style={{ padding: 18 }}>
                <div className="form-grid">
                  <div className="field">
                    <label htmlFor="n-proxy-env">{t.settings.proxyEnv}</label>
                    <Input
                      id="n-proxy-env"
                      value={String(cfg.proxy_url_env || '')}
                      onChange={(e) => patchRoot({ proxy_url_env: e.target.value || undefined })}
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                    />
                  </div>
                  <div className="field">
                    <label htmlFor="n-proxy-url">{t.settings.proxyUrl}</label>
                    <Input
                      id="n-proxy-url"
                      value={String(cfg.proxy_url || '')}
                      onChange={(e) => patchRoot({ proxy_url: e.target.value || undefined })}
                      placeholder="http://127.0.0.1:7890"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                    />
                  </div>
                  <div className="field" style={{ gridColumn: '1 / -1' }}>
                    <label htmlFor="n-ws">{t.settings.pluginWs}</label>
                    <Input
                      id="n-ws"
                      value={String(cfg.plugin_ws || '')}
                      onChange={(e) => patchRoot({ plugin_ws: e.target.value })}
                      placeholder="ws://127.0.0.1:9100"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                    />
                  </div>
                </div>
              </div>
            )}

            {section === 'developer' && (
              <>
                <div className="panel" style={{ padding: 18 }}>
                  <div className="form-grid">
                    <div className="field">
                      <label htmlFor="d-tick">{t.settings.devTickMs}</label>
                      <InputNumber
                        id="d-tick"
                        value={Number(cfg.tick_interval_ms || 4000)}
                        onChange={(v) => patchRoot({ tick_interval_ms: Number(v) || 4000 })}
                        style={{ width: '100%' }}
                      />
                    </div>
                    <div className="field">
                      <label htmlFor="d-stall">{t.settings.devStallThreshold}</label>
                      <InputNumber
                        id="d-stall"
                        value={Number(stall.repeat_threshold || 3)}
                        onChange={(v) => patchStall({ repeat_threshold: Number(v) || 3 })}
                        style={{ width: '100%' }}
                      />
                    </div>
                    <div className="field">
                      <label htmlFor="d-max">{t.settings.devStallMax}</label>
                      <InputNumber
                        id="d-max"
                        value={Number(stall.max_backoff_ms || 60000)}
                        onChange={(v) => patchStall({ max_backoff_ms: Number(v) || 60000 })}
                        style={{ width: '100%' }}
                      />
                    </div>
                    <div className="field">
                      <label htmlFor="d-risk">{t.settings.devRiskCap}</label>
                      <InputNumber
                        id="d-risk"
                        value={Number(risk.max_high_value_amount ?? 50000)}
                        onChange={(v) => patchRisk({ max_high_value_amount: Number(v) || 0 })}
                        style={{ width: '100%' }}
                      />
                    </div>
                  </div>
                  {slowKind === 'cli_subprocess' && (
                    <div className="field" style={{ marginTop: 14 }}>
                      <label htmlFor="d-sys">{t.settings.devSystemPrompt}</label>
                      <TextArea
                        id="d-sys"
                        value={readArg(cliArgs, '--system-prompt')}
                        onChange={(e) =>
                          patchSlow({ args: writeArg(cliArgs, '--system-prompt', e.target.value) })
                        }
                        autoSize={{ minRows: 2, maxRows: 4 }}
                      />
                    </div>
                  )}
                </div>

                <div className="panel" style={{ padding: 18 }}>
                  <h2 className="section-title">{t.settings.devWorldState}</h2>
                  <pre className="code-block mono">
                    {JSON.stringify(obs ?? {}, null, 2)}
                  </pre>
                </div>

                <div className="panel" style={{ padding: 18 }}>
                  <h2 className="section-title">{t.settings.devTelemetry}</h2>
                  <pre className="code-block mono">
                    {logs
                      .slice(0, 15)
                      .map((l) => `#${l.seq} [${l.kind}] ${JSON.stringify(l.payload)}`)
                      .join('\n')}
                  </pre>
                </div>

                <div className="panel" style={{ padding: 18 }}>
                  <h2 className="section-title">{t.settings.devRawJson}</h2>
                  <TextArea
                    className="mono"
                    value={jsonText}
                    onChange={(e) => setJsonText(e.target.value)}
                    autoSize={{ minRows: 8, maxRows: 20 }}
                    spellCheck={false}
                  />
                  <div style={{ display: 'flex', justifyContent: 'flex-end', marginTop: 10 }}>
                    <Button
                      htmlType="button"
                      variant="outline"
                      size="small"
                      onClick={async () => {
                        try {
                          const parsed = JSON.parse(jsonText) as AnyObj;
                          await api.putPlayerConfig(parsed);
                          setCfg(parsed);
                          toast.success(t.common.saved);
                        } catch (err) {
                          toast.error(String(err));
                        }
                      }}
                    >
                      {t.common.save} JSON
                    </Button>
                  </div>
                </div>
              </>
            )}
            </form>
          </div>
        </div>
      </section>
    </div>
  );
}
