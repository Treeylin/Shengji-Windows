import type { CSSProperties, ReactNode } from 'react';

export type IconName =
  | 'record'
  | 'stop'
  | 'mic'
  | 'volume'
  | 'camera'
  | 'star'
  | 'starFilled'
  | 'note'
  | 'sparkles'
  | 'gear'
  | 'books'
| 'importAudio'
| 'importFile'
| 'upload'
  | 'download'
  | 'search'
  | 'x'
  | 'check'
  | 'chevronDown'
  | 'chevronRight'
  | 'chevronLeft'
  | 'chevronUp'
  | 'more'
  | 'archive'
  | 'sidebar'
  | 'panelRight'
  | 'copy'
  | 'pencil'
  | 'play'
  | 'pause'
  | 'rewind'
  | 'forward'
  | 'clock'
  | 'warning'
  | 'alertCircle'
  | 'info'
  | 'trash'
  | 'undo'
  | 'redo'
  | 'link'
  | 'plus'
  | 'minus'
  | 'folder'
  | 'folderOpen'
  | 'folderPlus'
  | 'key'
  | 'shield'
  | 'book'
  | 'bookOpen'
  | 'wave'
  | 'refresh'
  | 'history'
  | 'arrowLeft'
  | 'arrowRight'
  | 'arrowUp'
  | 'arrowDown'
  | 'expand'
  | 'collapse'
  | 'external'
  | 'image'
  | 'imageOff'
  | 'list'
  | 'filter'
  | 'users'
  | 'user'
  | 'userPlus'
  | 'merge'
  | 'follow'
  | 'monitor'
  | 'fileText'
  | 'save'
  | 'eye'
  | 'cloud'
  | 'personWave'
  | 'checkCircle'
  | 'circleDashed'
  | 'circleQuestion'
  | 'windowIcon'
  | 'reconnect'
  | 'lock'
  | 'quote'
  | 'trashX'
  | 'dot';

const ICONS: Record<IconName, ReactNode> = {
  record: (
    <>
      <circle cx="12" cy="12" r="8" />
      <circle cx="12" cy="12" r="4" fill="currentColor" stroke="none" />
    </>
  ),
  stop: <rect x="7" y="7" width="10" height="10" rx="2" fill="currentColor" stroke="none" />,
  mic: (
    <>
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5 11a7 7 0 0 0 14 0M12 18v3M8.5 21h7" />
    </>
  ),
  volume: (
    <>
      <path d="M4 9.5v5h3.5L13 19V5L7.5 9.5H4z" />
      <path d="M16.5 9a4.5 4.5 0 0 1 0 6M19 6.5a8 8 0 0 1 0 11" />
    </>
  ),
  camera: (
    <>
      <path d="M4 8.5V6a2 2 0 0 1 2-2h2.5M15.5 4H18a2 2 0 0 1 2 2v2.5M20 15.5V18a2 2 0 0 1-2 2h-2.5M8.5 20H6a2 2 0 0 1-2-2v-2.5" />
      <circle cx="12" cy="12" r="3.2" />
    </>
  ),
  star: <path d="M12 3.6l2.55 5.17 5.7.83-4.12 4.02.97 5.68L12 16.62 6.9 19.3l.97-5.68L3.75 9.6l5.7-.83L12 3.6z" />,
  starFilled: (
    <path
      d="M12 3.6l2.55 5.17 5.7.83-4.12 4.02.97 5.68L12 16.62 6.9 19.3l.97-5.68L3.75 9.6l5.7-.83L12 3.6z"
      fill="currentColor"
    />
  ),
  note: (
    <>
      <path d="M5 5.5A2.5 2.5 0 0 1 7.5 3H16l3 3v12.5a2.5 2.5 0 0 1-2.5 2.5h-9A2.5 2.5 0 0 1 5 18.5" />
      <path d="M13.5 8.2l2.3 2.3-6.1 6.1-2.7.4.4-2.7 6.1-6.1z" />
    </>
  ),
  sparkles: (
    <>
      <path d="M11 4l1.5 4.1L16.6 9.6l-4.1 1.5L11 15.2 9.5 11.1 5.4 9.6l4.1-1.5L11 4z" />
      <path d="M18 14l.9 2.3 2.3.9-2.3.9L18 20.4l-.9-2.3-2.3-.9 2.3-.9L18 14z" />
    </>
  ),
  gear: (
    <>
      <circle cx="12" cy="12" r="3" />
      <path d="M19.4 13.5a7.7 7.7 0 0 0 0-3l1.7-1.3-1.9-3.3-2 .8a7.7 7.7 0 0 0-2.6-1.5L14.2 2h-4.4l-.4 2.2A7.7 7.7 0 0 0 6.8 5.7l-2-.8-1.9 3.3 1.7 1.3a7.7 7.7 0 0 0 0 3l-1.7 1.3 1.9 3.3 2-.8a7.7 7.7 0 0 0 2.6 1.5l.4 2.2h4.4l.4-2.2a7.7 7.7 0 0 0 2.6-1.5l2 .8 1.9-3.3-1.7-1.3z" />
    </>
  ),
  books: (
    <>
      <path d="M5 4.5h3v15H5zM9.5 4.5h3v15h-3zM14 5.4l2.8-.8 3.2 14.8-2.8.8L14 5.4z" />
    </>
  ),
  importAudio: (
    <>
      <path d="M9.2 17.2V6.6l7.6-1.7v9.1" />
      <circle cx="6.8" cy="17.5" r="2.4" />
      <circle cx="14.4" cy="15.1" r="2.4" />
      <path d="M19.6 12.2v5.2M17.5 15.3l2.1 2.1 2.1-2.1" />
    </>
  ),
  importFile: (
    <>
      <path d="M12 3v11M8 10l4 4 4-4" />
      <path d="M4 16v2.5A2.5 2.5 0 0 0 6.5 21h11a2.5 2.5 0 0 0 2.5-2.5V16" />
    </>
  ),
  upload: (
    <>
      <path d="M12 16V5M8 9l4-4 4 4" />
      <path d="M4 16v2.5A2.5 2.5 0 0 0 6.5 21h11a2.5 2.5 0 0 0 2.5-2.5V16" />
    </>
  ),
  download: (
    <>
      <path d="M12 4v11M8 11l4 4 4-4" />
      <path d="M4 16v2.5A2.5 2.5 0 0 0 6.5 21h11a2.5 2.5 0 0 0 2.5-2.5V16" />
    </>
  ),
  search: (
    <>
      <circle cx="10.8" cy="10.8" r="6.3" />
      <path d="M15.5 15.5L20 20" />
    </>
  ),
  x: <path d="M6 6l12 12M18 6L6 18" />,
  check: <path d="M5 12.5l4.3 4.3L19 7" />,
  chevronDown: <path d="M6 9.5l6 6 6-6" />,
  chevronRight: <path d="M9.5 6l6 6-6 6" />,
  chevronLeft: <path d="M14.5 6l-6 6 6 6" />,
  chevronUp: <path d="M6 14.5l6-6 6 6" />,
  more: (
    <>
      <circle cx="5.5" cy="12" r="1.3" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="1.3" fill="currentColor" stroke="none" />
      <circle cx="18.5" cy="12" r="1.3" fill="currentColor" stroke="none" />
    </>
  ),
  archive: (
    <>
      <path d="M4 5.5A1.5 1.5 0 0 1 5.5 4h13A1.5 1.5 0 0 1 20 5.5V8H4V5.5z" />
      <path d="M5.2 8v9.5A2.5 2.5 0 0 0 7.7 20h8.6a2.5 2.5 0 0 0 2.5-2.5V8" />
      <path d="M12 10.5v5M9.8 13.5l2.2 2.2 2.2-2.2" />
    </>
  ),
  sidebar: (
    <>
      <rect x="3.5" y="4.5" width="17" height="15" rx="2.5" />
      <path d="M9.5 4.5v15" />
    </>
  ),
  panelRight: (
    <>
      <rect x="3.5" y="4.5" width="17" height="15" rx="2.5" />
      <path d="M15 4.5v15" />
    </>
  ),
  copy: (
    <>
      <rect x="8.5" y="8.5" width="11" height="11" rx="2" />
      <path d="M15.5 8.5V6.5A2 2 0 0 0 13.5 4.5h-7A2 2 0 0 0 4.5 6.5v7a2 2 0 0 0 2 2h2" />
    </>
  ),
  pencil: (
    <>
      <path d="M4.5 19.5l.8-3.8L16 5a2.1 2.1 0 0 1 3 3L8.3 18.7l-3.8.8z" />
      <path d="M14.5 6.5l3 3" />
    </>
  ),
  play: <path d="M8 5.4v13.2L19 12 8 5.4z" fill="currentColor" stroke="none" />,
  pause: (
    <>
      <rect x="7" y="5" width="3.4" height="14" rx="1" fill="currentColor" stroke="none" />
      <rect x="13.6" y="5" width="3.4" height="14" rx="1" fill="currentColor" stroke="none" />
    </>
  ),
  rewind: (
    <>
      <path d="M4.5 12a7.5 7.5 0 1 0 2.2-5.3L4 9.4" />
      <path d="M4 4.8v4.6h4.6" />
      <text x="9.4" y="15.4" fontSize="7" fontWeight="600" fill="currentColor" stroke="none" fontFamily="Segoe UI, sans-serif">
        15
      </text>
    </>
  ),
  forward: (
    <>
      <path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3L20 9.4" />
      <path d="M20 4.8v4.6h-4.6" />
      <text x="9.4" y="15.4" fontSize="7" fontWeight="600" fill="currentColor" stroke="none" fontFamily="Segoe UI, sans-serif">
        15
      </text>
    </>
  ),
  clock: (
    <>
      <circle cx="12" cy="12" r="8.3" />
      <path d="M12 7.5V12l3 1.8" />
    </>
  ),
  warning: (
    <>
      <path d="M12 4.2L21 19.5H3L12 4.2z" />
      <path d="M12 9.5v4.6M12 17h.01" />
    </>
  ),
  alertCircle: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 7.8v5M12 16.2h.01" />
    </>
  ),
  info: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 11v5M12 7.8h.01" />
    </>
  ),
  trash: (
    <>
      <path d="M4.5 7h15M9.5 7V4.8h5V7M6.5 7l.8 11.7A2 2 0 0 0 9.3 20.5h5.4a2 2 0 0 0 2-1.8L17.5 7" />
      <path d="M10 11v5.5M14 11v5.5" />
    </>
  ),
  trashX: (
    <>
      <path d="M4.5 7h15M9.5 7V4.8h5V7M6.5 7l.8 11.7A2 2 0 0 0 9.3 20.5h5.4a2 2 0 0 0 2-1.8L17.5 7" />
      <path d="M10 11l4 4M14 11l-4 4" />
    </>
  ),
  undo: (
    <>
      <path d="M9 6.5L4.5 11 9 15.5" />
      <path d="M4.5 11h9a6 6 0 0 1 0 12H11" />
    </>
  ),
  redo: (
    <>
      <path d="M15 6.5L19.5 11 15 15.5" />
      <path d="M19.5 11h-9a6 6 0 0 0 0 12H13" />
    </>
  ),
  link: (
    <>
      <path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1.2 1.2" />
      <path d="M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1.2-1.2" />
    </>
  ),
  plus: <path d="M12 5v14M5 12h14" />,
  minus: <path d="M5 12h14" />,
  folder: <path d="M3.5 7A2 2 0 0 1 5.5 5h4l2 2.2h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V7z" />,
  folderOpen: (
    <>
      <path d="M3.5 8V6.5a2 2 0 0 1 2-2h4l2 2.2h6.5a2 2 0 0 1 2 2V10" />
      <path d="M3.5 10h17l-1.6 7.4a2 2 0 0 1-2 1.6H5.5a2 2 0 0 1-2-2L3.5 10z" />
    </>
  ),
  folderPlus: (
    <>
      <path d="M3.5 7A2 2 0 0 1 5.5 5h4l2 2.2h7a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V7z" />
      <path d="M12 11v5M9.5 13.5h5" />
    </>
  ),
  key: (
    <>
      <circle cx="8" cy="15.5" r="4" />
      <path d="M11 12.5L19.5 4M16 7.5l2.2 2.2M13.7 9.8l2 2" />
    </>
  ),
  shield: (
    <>
      <path d="M12 3.2l7 2.6v5.4c0 4.4-2.8 7.7-7 9.6-4.2-1.9-7-5.2-7-9.6V5.8l7-2.6z" />
      <path d="M9 12l2.2 2.2L15.2 10" />
    </>
  ),
  book: (
    <>
      <path d="M5 4.5h9.5A3.5 3.5 0 0 1 18 8v11.5H8.5A3.5 3.5 0 0 1 5 16V4.5z" />
      <path d="M5 15.5A2.5 2.5 0 0 1 7.5 13H18" />
    </>
  ),
  bookOpen: (
    <>
      <path d="M12 6.2C10 4.8 7.4 4.5 4 5v13c3.4-.5 6-.2 8 1.2 2-1.4 4.6-1.7 8-1.2V5c-3.4-.5-6-.2-8 1.2z" />
      <path d="M12 6.2v13" />
    </>
  ),
  wave: (
    <>
      <path d="M4 10v4M7.5 7v10M11 4v16M14.5 8v8M18 6v12M21 10v4" />
    </>
  ),
  refresh: (
    <>
      <path d="M20 11a8 8 0 1 0-2.2 6" />
      <path d="M20 5v6h-6" />
    </>
  ),
  history: (
    <>
      <path d="M4 12a8 8 0 1 0 2.4-5.7L4 8.6" />
      <path d="M4 4v4.6h4.6M12 8v4.3l3 1.8" />
    </>
  ),
  arrowLeft: <path d="M19 12H5M11 6l-6 6 6 6" />,
  arrowRight: <path d="M5 12h14M13 6l6 6-6 6" />,
  arrowUp: <path d="M12 19V5M6 11l6-6 6 6" />,
  arrowDown: <path d="M12 5v14M6 13l6 6 6-6" />,
  expand: <path d="M9 4H4v5M15 4h5v5M9 20H4v-5M20 15v5h-5M4 4l6 6M20 4l-6 6M4 20l6-6M20 20l-6-6" />,
  collapse: <path d="M4 9h5V4M20 9h-5V4M4 15h5v5M20 15h-5v5" />,
  external: (
    <>
      <path d="M13 5h6v6M19 5l-8 8" />
      <path d="M11 6H6a2 2 0 0 0-2 2v10a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-5" />
    </>
  ),
  image: (
    <>
      <rect x="3.5" y="5" width="17" height="14" rx="2.5" />
      <circle cx="9" cy="10" r="1.5" />
      <path d="M4 17l5-4.2 3.5 2.9L16 12l4 3.6" />
    </>
  ),
  imageOff: (
    <>
      <rect x="3.5" y="5" width="17" height="14" rx="2.5" />
      <path d="M4 4l16 16M9 10h.01M4 17l4-3.2M20 17l-4-3.3" />
    </>
  ),
  list: (
    <>
      <path d="M9 6h11M9 12h11M9 18h11" />
      <circle cx="4.6" cy="6" r="1" fill="currentColor" stroke="none" />
      <circle cx="4.6" cy="12" r="1" fill="currentColor" stroke="none" />
      <circle cx="4.6" cy="18" r="1" fill="currentColor" stroke="none" />
    </>
  ),
  filter: (
    <>
      <path d="M4 6h16M7 12h10M10 18h4" />
    </>
  ),
  users: (
    <>
      <circle cx="9" cy="8.5" r="3.2" />
      <path d="M3.5 19.5c.4-3 2.7-4.8 5.5-4.8s5.1 1.8 5.5 4.8" />
      <path d="M15.5 6.2a3 3 0 0 1 0 5.6M17.2 15.4c2 .5 3.2 2.1 3.5 4.1" />
    </>
  ),
  user: (
    <>
      <circle cx="12" cy="8.2" r="3.5" />
      <path d="M5.5 20c.5-3.5 3.1-5.5 6.5-5.5s6 2 6.5 5.5" />
    </>
  ),
  userPlus: (
    <>
      <circle cx="10" cy="8.2" r="3.4" />
      <path d="M3.5 19.8c.5-3.4 3-5.3 6.5-5.3 1 0 2 .2 2.8.6M18 13.5v6M15 16.5h6" />
    </>
  ),
  merge: (
    <>
      <path d="M6 4v5.5c0 2.5 1.7 3.5 4 3.5h8M14 9l4 4-4 4" />
      <path d="M6 20v-3" />
    </>
  ),
  follow: (
    <>
      <path d="M4 6h16M4 11h9M4 16h6M15 13v7M12.5 17.5L15 20l2.5-2.5" />
    </>
  ),
  monitor: (
    <>
      <rect x="3" y="4.5" width="18" height="12" rx="2.2" />
      <path d="M8.5 20h7M12 16.5V20" />
    </>
  ),
  fileText: (
    <>
      <path d="M6 3.5h8l4 4V19a1.5 1.5 0 0 1-1.5 1.5h-10A1.5 1.5 0 0 1 5 19V5a1.5 1.5 0 0 1 1-1.5z" />
      <path d="M14 3.5V8h4M8.5 12h7M8.5 15.5h7" />
    </>
  ),
  save: (
    <>
      <path d="M5 4h11l3 3v12a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1z" />
      <path d="M8 4v5h7V4M8 20v-6h8v6" />
    </>
  ),
  eye: (
    <>
      <path d="M2.8 12S6 5.8 12 5.8 21.2 12 21.2 12 18 18.2 12 18.2 2.8 12 2.8 12z" />
      <circle cx="12" cy="12" r="2.8" />
    </>
  ),
  cloud: (
    <>
      <path d="M7 18.5a4.5 4.5 0 0 1-.6-8.95A6 6 0 0 1 18 10a4.2 4.2 0 0 1 .5 8.5H7z" />
    </>
  ),
  personWave: (
    <>
      <circle cx="9" cy="8" r="3.2" />
      <path d="M3.5 19.5c.4-3 2.7-4.8 5.5-4.8 1.3 0 2.5.3 3.5 1" />
      <path d="M15.5 8.5c1.4 1.4 1.4 3.6 0 5M18.5 6c2.6 2.7 2.6 7.3 0 10" />
    </>
  ),
  checkCircle: (
    <>
      <circle cx="12" cy="12" r="8.6" />
      <path d="M8.2 12.2l2.5 2.5 5.1-5.2" />
    </>
  ),
  circleDashed: <circle cx="12" cy="12" r="7.5" strokeDasharray="2.6 3.2" />,
  circleQuestion: (
    <>
      <circle cx="12" cy="12" r="8.6" />
      <path d="M9.6 9.3a2.5 2.5 0 1 1 3.8 2.2c-.9.5-1.4 1.1-1.4 2.1M12 16.6h.01" />
    </>
  ),
  windowIcon: (
    <>
      <rect x="3" y="5" width="18" height="14" rx="2.5" />
      <path d="M3 9h18" />
      <circle cx="7" cy="12.5" r="1" fill="currentColor" stroke="none" />
      <circle cx="10.5" cy="12.5" r="1" fill="currentColor" stroke="none" />
    </>
  ),
  reconnect: (
    <>
      <path d="M20 11a8 8 0 0 0-14.2-4.4L4 8.5" />
      <path d="M4 4v4.5h4.5M4 13a8 8 0 0 0 14.2 4.4L20 15.5" />
      <path d="M20 20v-4.5h-4.5" />
    </>
  ),
  lock: (
    <>
      <rect x="4.5" y="10" width="15" height="10" rx="2.2" />
      <path d="M8 10V7.5a4 4 0 0 1 8 0V10M12 14v2.5" />
    </>
  ),
  quote: <path d="M9 7H5.5A1.5 1.5 0 0 0 4 8.5v3A1.5 1.5 0 0 0 5.5 13H8v1.4C8 15.6 7 16.5 5.6 16.8M19 7h-3.5A1.5 1.5 0 0 0 14 8.5v3a1.5 1.5 0 0 0 1.5 1.5H18v1.4c0 1.2-1 2.1-2.4 2.4" />,
  dot: <circle cx="12" cy="12" r="3" fill="currentColor" stroke="none" />,
};

export interface IconProps {
  name: IconName;
  size?: number;
  strokeWidth?: number;
  className?: string;
  style?: CSSProperties;
  title?: string;
}

export function Icon({ name, size = 20, strokeWidth = 1.7, className, style, title }: IconProps): JSX.Element {
  return (
    <svg
      className={className}
      style={style}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden={title ? undefined : true}
      role={title ? 'img' : undefined}
      focusable="false"
    >
      {title ? <title>{title}</title> : null}
      {ICONS[name]}
    </svg>
  );
}
