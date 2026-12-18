/**
 * 截图快门柔光窗口（?win=shutter）。
 * 覆盖整个屏幕的四周向内渐隐柔光，中心透明；约 380ms 后由宿主销毁窗口。
 * 不初始化业务 store、不发起任何 IPC、不接收鼠标事件、无文字。
 */
export function ShutterWindow(): JSX.Element {
  return <div className="shutter-flash" data-testid="shutter-flash" aria-hidden="true" />;
}

export default ShutterWindow;
