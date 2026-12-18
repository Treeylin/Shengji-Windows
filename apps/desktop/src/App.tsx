import { useEffect } from 'react';
import { detectWindowKind } from '@/api/bridge';
import type { WindowKind } from '@/api/extensions';
import { useAppStore } from '@/store/app';
import { Button, Spinner, ToastHost, TooltipLayer, ConfirmHost } from '@/components/ui';
import { MainWindow } from '@/components/Shell';
import { Settings } from '@/components/Settings';
import { Library } from '@/components/Library';
import { Hud } from '@/components/Hud';
import { LightboxWindow } from '@/components/LightboxWindow';
import { ShutterWindow } from '@/components/ShutterWindow';

const WINDOW_TITLES: Record<WindowKind, string> = {
  main: '声迹',
  preferences: '声迹设置',
  library: '本机声纹与术语库',
  hud: '录音悬浮条',
  lightbox: '截图',
  shutter: '截图',
};

function BootScreen(): JSX.Element {
  const booting = useAppStore((s) => s.booting);
  const booted = useAppStore((s) => s.booted);
  const bootError = useAppStore((s) => s.bootError);
  const retryBoot = useAppStore((s) => s.retryBoot);
  const windowKind = useAppStore((s) => s.windowKind);

  if (bootError && !booted) {
    return (
      <div className="boot-screen" data-testid="boot-error">
        <div className="boot-card">
          <div className="boot-mark" aria-hidden="true">
            <span className="boot-mark-dot" />
          </div>
          <h1 className="boot-title">无法启动声迹</h1>
          <p className="boot-text">{bootError}</p>
          <p className="boot-text boot-text-secondary">
            请确认声迹桌面服务正在运行。如果问题持续，可以重启应用或重新打开这个窗口。
          </p>
          <Button
            variant="primary"
            icon="refresh"
            busy={booting}
            onClick={() => void retryBoot()}
            data-testid="boot-retry"
          >
            重试
          </Button>
          <div className="boot-kind">{windowKind === 'preferences' ? '设置窗口' : windowKind === 'library' ? '资料库窗口' : windowKind === 'hud' ? '录音悬浮条' : windowKind === 'lightbox' ? '截图窗口' : '主窗口'}</div>
        </div>
      </div>
    );
  }
  return (
    <div className="boot-screen" data-testid="boot-loading">
      <div className="boot-card">
        <Spinner size={24} />
        <h1 className="boot-title">正在启动声迹…</h1>
        <p className="boot-text">正在读取设置和会议资料。</p>
      </div>
    </div>
  );
}

export function App(): JSX.Element {
  const detectedKind = detectWindowKind();
  const windowKind = useAppStore((s) => s.windowKind);
  const booted = useAppStore((s) => s.booted);
  const booting = useAppStore((s) => s.booting);
  const initialized = useAppStore((s) => s.initialized);

  useEffect(() => {
    const kind = detectedKind;
    document.documentElement.dataset.window = kind;
    if (document.body) document.body.dataset.window = kind;
    document.title = WINDOW_TITLES[kind];
    if (kind === 'shutter') return;
    void useAppStore.getState().init(kind);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (detectedKind === 'shutter') {
    // 快门窗口不初始化业务 store，直接渲染柔光层。
    return <ShutterWindow />;
  }

  const bootPending = !initialized || (!booted && !useAppStore.getState().bootError);
  if (bootPending || (booting && !booted)) {
    return <BootScreen />;
  }

  if (!booted) {
    return <BootScreen />;
  }

  let content: JSX.Element;
  switch (windowKind) {
    case 'preferences':
      content = <Settings />;
      break;
    case 'library':
      content = <Library />;
      break;
    case 'hud':
      content = <Hud />;
      break;
    case 'lightbox':
      content = <LightboxWindow />;
      break;
    case 'shutter':
      content = <ShutterWindow />;
      break;
    default:
      content = <MainWindow />;
      break;
  }

  return (
    <>
      {content}
      {windowKind !== 'shutter' ? (
        <>
          <TooltipLayer />
          <ToastHost />
          <ConfirmHost />
        </>
      ) : null}
    </>
  );
}

export default App;
