import type { ReactNode } from 'react';
import type { Citation } from '@/api/contracts';
import { isMeetingTimeHref, resolveEvidenceHref } from './evidence';

export interface MarkdownProps {
  markdown: string;
  citations?: Citation[];
  onJump?: (citation: Citation) => void;
  onJumpError?: (message: string) => void;
  testId?: string;
  className?: string;
}

interface InlineContext {
  citations: Citation[];
  onJump?: (citation: Citation) => void;
  onJumpError?: (message: string) => void;
  keyPrefix: string;
}

function renderInline(text: string, ctx: InlineContext, allowLinks = true): ReactNode[] {
  const out: ReactNode[] = [];
  const pattern = allowLinks
    ? /(\*\*([^*]+)\*\*|`([^`]+)`|\[([^\]]+)\]\(([^)\s]+)\)|\[(\d{1,2}:\d{2}(?::\d{2})?)\s+([TINH])(\d+)\]|\*([^*]+)\*)/g
    : /(\*\*([^*]+)\*\*|`([^`]+)`|\*([^*]+)\*)/g;
  let last = 0;
  let index = 0;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(text)) !== null) {
    if (match.index > last) out.push(text.slice(last, match.index));
    const raw = match[0];
    const key = `${ctx.keyPrefix}-i${index}`;
    index += 1;
    if (raw.startsWith('**') && match[2] !== undefined) {
      out.push(
        <strong key={key}>{renderInline(match[2], { ...ctx, keyPrefix: key }, allowLinks)}</strong>,
      );
    } else if (raw.startsWith('`') && match[3] !== undefined) {
      out.push(<code key={key}>{match[3]}</code>);
    } else if (raw.startsWith('[') && match[4] !== undefined && match[5] !== undefined) {
      const label = match[4];
      const href = match[5];
      if (isMeetingTimeHref(href)) {
        const resolved = resolveEvidenceHref(href, ctx.citations);
        const citation = resolved.ok ? resolved.citation : null;
        const tip = citation
          ? citation.quote
            ? `依据：${citation.quote}`
            : '查看这句原文'
          : resolved.ok
            ? '查看这句原文'
            : resolved.message;
        out.push(
          <button
            key={key}
            type="button"
            className={`md-evidence${citation ? '' : ' is-stale'}`}
            data-testid="evidence-link"
            data-ref={label}
            data-tip={tip}
            aria-label={`引用 ${label}`}
            onClick={(event) => {
              event.stopPropagation();
              if (citation) ctx.onJump?.(citation);
              else ctx.onJumpError?.(resolved.ok ? '这条引用无法定位。' : resolved.message);
            }}
          >
            {label}
          </button>,
        );
      } else {
        // 非 meetingtime: URL 不赋予跳转权限，只作纯文本展示。
        out.push(
          <span key={key} className="md-url">
            {label}
          </span>,
        );
      }
    } else if (match[6] !== undefined && match[7] !== undefined && match[8] !== undefined) {
      // 引擎与 Mac 导入纪要中的引用是纯文本 `[mm:ss Tn]` / `[mm:ss In|Nn|Hn]`（长会为 hh:mm:ss），
      // 这里按同一条引用解析规则转成可点击证据；无法核对时保留“引用需复核”态。
      const clock = match[6];
      const kind = match[7];
      const ordinal = match[8];
      const parts = clock.split(':').map(Number);
      const seconds = parts.length === 3 ? parts[0] * 3600 + parts[1] * 60 + parts[2] : parts[0] * 60 + parts[1];
      const href = `meetingtime:${seconds}/${kind}${ordinal}`;
      const resolution = resolveEvidenceHref(href, ctx.citations);
      const citation = resolution.ok ? resolution.citation : null;
      const label = raw;
      const tip = citation
        ? citation.quote
          ? `依据：${citation.quote}`
          : '查看这句原文'
        : resolution.ok
          ? '查看这句原文'
          : resolution.message;
      out.push(
        <button
          key={key}
          type="button"
          className={`md-evidence${citation ? '' : ' is-stale'}`}
          data-testid="evidence-link"
          data-ref={`${kind}${ordinal}`}
          data-tip={tip}
          aria-label={`引用 ${label}`}
          onClick={(event) => {
            event.stopPropagation();
            if (citation) ctx.onJump?.(citation);
            else ctx.onJumpError?.(resolution.ok ? '这条引用无法定位。' : resolution.message);
          }}
        >
          {label}
        </button>,
      );
    } else if (raw.startsWith('*')) {
      const inner = allowLinks ? match[9] : match[4];
      if (inner !== undefined) {
        out.push(<em key={key}>{renderInline(inner, { ...ctx, keyPrefix: key }, allowLinks)}</em>);
      } else {
        out.push(raw);
      }
    } else {
      out.push(raw);
    }
    last = match.index + raw.length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

function splitTableRow(line: string): string[] {
  let s = line.trim();
  if (s.startsWith('|')) s = s.slice(1);
  if (s.endsWith('|')) s = s.slice(0, -1);
  return s.split('|').map((cell) => cell.trim());
}

function isTableSeparator(line: string): boolean {
  const s = line.trim();
  if (!s.includes('-')) return false;
  return /^\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?$/.test(s);
}

function isBlockStart(lines: string[], i: number): boolean {
  const line = lines[i] ?? '';
  const t = line.trim();
  if (!t) return true;
  if (/^#{1,6}\s+/.test(t)) return true;
  if (/^```/.test(t)) return true;
  if (/^>\s?/.test(t)) return true;
  if (/^([-*+])\s+/.test(t)) return true;
  if (/^\d+[.)]\s+/.test(t)) return true;
  if (/^---+$/.test(t)) return true;
  if (t.includes('|') && isTableSeparator(lines[i + 1] ?? '')) return true;
  return false;
}

/** 受控 Markdown 渲染：不执行原始 HTML/脚本，只处理白名单块与 meetingtime: 业务引用。 */
export function MarkdownBlocks({ markdown, citations = [], onJump, onJumpError, testId, className }: MarkdownProps): JSX.Element {
  const lines = (markdown ?? '').replace(/\r\n?/g, '\n').split('\n');
  const ctx: InlineContext = { citations, onJump, onJumpError, keyPrefix: 'md' };
  const blocks: ReactNode[] = [];
  let i = 0;
  let blockKey = 0;
  const nextKey = (): string => `b${blockKey++}`;

  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();
    if (!trimmed) {
      i += 1;
      continue;
    }
    const key = nextKey();

    // 围栏代码块
    if (/^```/.test(trimmed)) {
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !/^```/.test(lines[i].trim())) {
        codeLines.push(lines[i]);
        i += 1;
      }
      if (i < lines.length) i += 1;
      blocks.push(
        <pre key={key} className="md-code">
          <code>{codeLines.join('\n')}</code>
        </pre>,
      );
      continue;
    }

    // 标题
    const heading = /^(#{1,6})\s+(.*)$/.exec(trimmed);
    if (heading) {
      const level = heading[1].length;
      const content = renderInline(heading[2], { ...ctx, keyPrefix: `${key}-h` });
      if (level <= 2) blocks.push(<h2 key={key} className="md-h md-h1">{content}</h2>);
      else blocks.push(<h3 key={key} className="md-h md-h3">{content}</h3>);
      i += 1;
      continue;
    }

    // 分隔线
    if (/^---+$/.test(trimmed)) {
      blocks.push(<hr key={key} className="md-hr" />);
      i += 1;
      continue;
    }

    // 表格
    if (trimmed.includes('|') && isTableSeparator(lines[i + 1] ?? '')) {
      const header = splitTableRow(trimmed);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].trim() && lines[i].includes('|')) {
        rows.push(splitTableRow(lines[i]));
        i += 1;
      }
      blocks.push(
        <div key={key} className="md-table-wrap">
          <table className="md-table">
            <thead>
              <tr>
                {header.map((cell, ci) => (
                  <th key={`${key}-h-${ci}`}>{renderInline(cell, { ...ctx, keyPrefix: `${key}-th${ci}` })}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((row, ri) => (
                <tr key={`${key}-r${ri}`}>
                  {header.map((_, ci) => (
                    <td key={`${key}-r${ri}-c${ci}`}>
                      {renderInline(row[ci] ?? '', { ...ctx, keyPrefix: `${key}-r${ri}c${ci}` })}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>,
      );
      continue;
    }

    // 引用块
    if (/^>\s?/.test(trimmed)) {
      const quoteLines: string[] = [];
      while (i < lines.length && /^>\s?/.test(lines[i].trim())) {
        quoteLines.push(lines[i].trim().replace(/^>\s?/, ''));
        i += 1;
      }
      const inner: ReactNode[] = [];
      let q = 0;
      while (q < quoteLines.length) {
        if (!quoteLines[q].trim()) {
          q += 1;
          continue;
        }
        const parts: string[] = [];
        while (q < quoteLines.length && quoteLines[q].trim()) {
          parts.push(quoteLines[q]);
          q += 1;
        }
        inner.push(
          <p key={`${key}-q${inner.length}`} className="md-p">
            {renderInline(parts.join('\n'), { ...ctx, keyPrefix: `${key}-q${inner.length}` })}
          </p>,
        );
      }
      blocks.push(
        <blockquote key={key} className="md-quote">
          {inner}
        </blockquote>,
      );
      continue;
    }

    // 无序列表
    if (/^([-*+])\s+/.test(trimmed)) {
      const items: ReactNode[] = [];
      while (i < lines.length && /^([-*+])\s+/.test(lines[i].trim())) {
        const itemText = lines[i].trim().replace(/^([-*+])\s+/, '');
        items.push(
          <li key={`${key}-li${items.length}`}>
            {renderInline(itemText, { ...ctx, keyPrefix: `${key}-li${items.length}` })}
          </li>,
        );
        i += 1;
      }
      blocks.push(
        <ul key={key} className="md-list">
          {items}
        </ul>,
      );
      continue;
    }

    // 有序列表
    if (/^\d+[.)]\s+/.test(trimmed)) {
      const items: ReactNode[] = [];
      while (i < lines.length && /^\d+[.)]\s+/.test(lines[i].trim())) {
        const itemText = lines[i].trim().replace(/^\d+[.)]\s+/, '');
        items.push(
          <li key={`${key}-li${items.length}`}>
            {renderInline(itemText, { ...ctx, keyPrefix: `${key}-li${items.length}` })}
          </li>,
        );
        i += 1;
      }
      blocks.push(
        <ol key={key} className="md-list md-ol">
          {items}
        </ol>,
      );
      continue;
    }

    // 段落：连续行直到空行或下一个块起点。
    const paraLines: string[] = [];
    while (i < lines.length) {
      if (!lines[i].trim()) break;
      if (paraLines.length > 0 && isBlockStart(lines, i)) break;
      paraLines.push(lines[i]);
      i += 1;
    }
    blocks.push(
      <p key={key} className="md-p">
        {renderInline(paraLines.join('\n').replace(/\n+$/, ''), { ...ctx, keyPrefix: key })}
      </p>,
    );
  }

  return (
    <div className={`md-body${className ? ` ${className}` : ''}`} data-testid={testId ?? 'markdown-body'}>
      {blocks.length > 0 ? blocks : <p className="md-p md-empty">（无正文）</p>}
    </div>
  );
}

export { renderInline };
