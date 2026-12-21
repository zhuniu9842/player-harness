import {
  ActionIcon,
  AgentAvatar,
  ConfigProvider,
  Flexbox,
  SideNav,
  ToastHost,
  setLobeTheme,
} from '@lobehub/ui';
import {
  Brain,
  Languages,
  MessageSquare,
  Monitor,
  Moon,
  Radio,
  Settings,
  Sun,
} from 'lucide-react';
import { motion } from 'motion/react';
import { useCallback, useEffect, useState } from 'react';

import { api, type HealthResponse } from './api';
import { dicts, type Lang } from './i18n';
import ChannelsView from './pages/ChannelsView';
import ChatView from './pages/ChatView';
import MemoryView from './pages/MemoryView';
import SettingsView from './pages/SettingsView';

type TabKey = 'chat' | 'memory' | 'channels' | 'settings';
type ThemeMode = 'system' | 'light' | 'dark';

function resolveAppearance(mode: ThemeMode): 'light' | 'dark' {
  if (mode === 'light' || mode === 'dark') return mode;
  return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

export default function App() {
  const [tab, setTab] = useState<TabKey>('chat');
  const [lang, setLang] = useState<Lang>(() => {
    try {
      return localStorage.getItem('gh-lang') === 'en' ? 'en' : 'zh';
    } catch {
      return 'zh';
    }
  });
  const [themeMode, setThemeMode] = useState<ThemeMode>(() => {
    try {
      const s = localStorage.getItem('color-scheme');
      return s === 'light' || s === 'dark' ? s : 'system';
    } catch {
      return 'system';
    }
  });
  const [health, setHealth] = useState<HealthResponse | null>(null);

  const t = dicts[lang];

  useEffect(() => {
    document.documentElement.lang = lang === 'zh' ? 'zh-CN' : 'en';
    try {
      localStorage.setItem('gh-lang', lang);
    } catch {
      // Ignore storage errors
    }
  }, [lang]);

  useEffect(() => {
    const apply = () => {
      const meta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
      if (meta) {
        meta.content = themeMode === 'system' ? 'light dark' : themeMode;
      }
      setLobeTheme({ appearance: resolveAppearance(themeMode) });
    };
    apply();
    try {
      if (themeMode === 'system') localStorage.removeItem('color-scheme');
      else localStorage.setItem('color-scheme', themeMode);
    } catch {
      // Ignore storage errors
    }
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = () => {
      if (themeMode === 'system') apply();
    };
    const onStorage = (e: StorageEvent) => {
      if (e.key === 'color-scheme') {
        setThemeMode(e.newValue === 'light' || e.newValue === 'dark' ? e.newValue : 'system');
      }
    };
    mq.addEventListener('change', onChange);
    window.addEventListener('storage', onStorage);
    return () => {
      mq.removeEventListener('change', onChange);
      window.removeEventListener('storage', onStorage);
    };
  }, [themeMode]);

  const refreshHealth = useCallback(async () => {
    try {
      setHealth(await api.health());
    } catch {
      // Quietly ignore offline polls
    }
  }, []);

  useEffect(() => {
    void refreshHealth();
    const id = window.setInterval(() => void refreshHealth(), 6000);
    return () => window.clearInterval(id);
  }, [refreshHealth]);

  const cycleTheme = () => {
    setThemeMode((m) => (m === 'system' ? 'dark' : m === 'dark' ? 'light' : 'system'));
  };

  const themeIcon = themeMode === 'dark' ? Moon : themeMode === 'light' ? Sun : Monitor;
  const themeLabel =
    themeMode === 'dark' ? t.theme.dark : themeMode === 'light' ? t.theme.light : t.theme.system;

  const navItems: { key: TabKey; label: string; icon: typeof MessageSquare }[] = [
    { key: 'chat', label: t.nav.chat, icon: MessageSquare },
    { key: 'memory', label: t.nav.memory, icon: Brain },
    { key: 'channels', label: t.nav.channels, icon: Radio },
    { key: 'settings', label: t.nav.settings, icon: Settings },
  ];

  return (
    <ConfigProvider motion={motion} locale={lang === 'zh' ? 'zh-CN' : 'en-US'}>
      <ToastHost />
      <div className="app-shell">
        <SideNav
          avatar={
            <AgentAvatar
              animated
              state={health?.ok ? 'idle' : 'waiting'}
              shape="lobot"
              color="ink"
              size={36}
              name={health?.player_id || 'ai_player_01'}
            />
          }
          topActions={
            <Flexbox gap={6} align="center">
              {navItems.map((item) => (
                <ActionIcon
                  key={item.key}
                  active={tab === item.key}
                  aria-label={item.label}
                  icon={item.icon}
                  size="large"
                  title={item.label}
                  tooltipProps={{ placement: 'right' }}
                  onClick={() => setTab(item.key)}
                />
              ))}
            </Flexbox>
          }
          bottomActions={
            <Flexbox gap={6} align="center">
              <ActionIcon
                aria-label={lang === 'zh' ? 'English' : '中文'}
                icon={Languages}
                size="large"
                title={lang === 'zh' ? 'English' : '中文'}
                tooltipProps={{ placement: 'right' }}
                onClick={() => setLang((l) => (l === 'zh' ? 'en' : 'zh'))}
              />
              <ActionIcon
                aria-label={themeLabel}
                icon={themeIcon}
                size="large"
                title={themeLabel}
                tooltipProps={{ placement: 'right' }}
                onClick={cycleTheme}
              />
            </Flexbox>
          }
        />

        <main className="app-main">
          {tab === 'chat' && (
            <ChatView t={t} health={health} onRefreshHealth={() => void refreshHealth()} />
          )}
          {tab === 'memory' && <MemoryView t={t} />}
          {tab === 'channels' && (
            <ChannelsView t={t} onRefreshHealth={() => void refreshHealth()} />
          )}
          {tab === 'settings' && <SettingsView t={t} />}
        </main>
      </div>
    </ConfigProvider>
  );
}
