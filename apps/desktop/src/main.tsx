import { createRoot } from 'react-dom/client';
import { detectWindowKind } from '@/api/bridge';
import { App } from '@/App';
import '@/styles/index.css';

// 在任何绘制前标出窗口类型：快门/悬浮条窗口的透明背景依赖该属性。
const kind = detectWindowKind();
document.documentElement.dataset.window = kind;
document.body.dataset.window = kind;

const container = document.getElementById('root');
if (container) {
  createRoot(container).render(<App />);
}
