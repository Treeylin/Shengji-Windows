import type { Template } from '@/api/contracts';
import { utf8Bytes } from './format';

export interface SkillDraft {
  name: string;
  body: string;
}

export type SkillStateKind = 'current-clean' | 'selected-clean' | 'new' | 'dirty' | 'save-failed' | 'delete-confirm';

export const SKILL_NAME_MAX = 60;
export const SKILL_BODY_MAX_BYTES = 18_000;
export const SKILL_MAX_COUNT = 34;

export function emptySkillDraft(): SkillDraft {
  return { name: '', body: '' };
}

export function skillDraftFrom(template: Template | null | undefined): SkillDraft {
  return { name: template?.name ?? '', body: template?.body ?? '' };
}

export function skillDraftEquals(a: SkillDraft, b: SkillDraft): boolean {
  return a.name === b.name && a.body === b.body;
}

export interface SkillDirtyInput {
  selectedId: string | null;
  editingNew: boolean;
  draft: SkillDraft;
  templates: Template[];
}

/** 选中未改 / 新建未填 / 已修改。 */
export function isSkillDirty(input: SkillDirtyInput): boolean {
  if (input.editingNew) {
    return input.draft.name.trim().length > 0 || input.draft.body.trim().length > 0;
  }
  const selected = input.templates.find((t) => t.id === input.selectedId);
  if (!selected) return false;
  return !skillDraftEquals(input.draft, { name: selected.name, body: selected.body });
}

export interface SkillStateInput extends SkillDirtyInput {
  saveError: string | null;
  deleteConfirm: boolean;
}

/** 模板编辑六态：当前未改 / 仅选中未改 / 正在新建 / 已修改 / 保存失败 / 删除确认。 */
export function deriveSkillState(input: SkillStateInput): SkillStateKind {
  if (input.deleteConfirm) return 'delete-confirm';
  if (input.saveError) return 'save-failed';
  if (input.editingNew) return 'new';
  if (isSkillDirty(input)) return 'dirty';
  const selected = input.templates.find((t) => t.id === input.selectedId);
  return selected?.active ? 'current-clean' : 'selected-clean';
}

export interface SkillValidationResult {
  ok: boolean;
  message?: string;
  nameError?: string;
  bodyError?: string;
}

export function validateSkillDraft(draft: SkillDraft): SkillValidationResult {
  const name = draft.name.trim();
  const body = draft.body;
  let nameError: string | undefined;
  let bodyError: string | undefined;
  if (!name || name.length > SKILL_NAME_MAX || /[\r\n]/.test(name)) nameError = '请输入 1–60 字的 Skill 名称。';
  if (!body.trim()) bodyError = '正文不能为空。';
  else if (utf8Bytes(body) > SKILL_BODY_MAX_BYTES) bodyError = '正文不能超过 18 KB。';
  if (nameError || bodyError) {
    return {
      ok: false,
      message: '请输入 1–60 字的 Skill 名称和不超过 18 KB 的 Markdown 正文。',
      ...(nameError ? { nameError } : {}),
      ...(bodyError ? { bodyError } : {}),
    };
  }
  return { ok: true };
}

/** 保存为空/非法、或已修改但未通过校验时禁用保存。 */
export function canSaveSkill(input: { draft: SkillDraft; editingNew: boolean; templates: Template[]; selectedId: string | null; saving: boolean }): boolean {
  if (input.saving) return false;
  if (!validateSkillDraft(input.draft).ok) return false;
  if (!input.editingNew && input.selectedId && !isSkillDirty({ editingNew: false, draft: input.draft, templates: input.templates, selectedId: input.selectedId })) {
    return false;
  }
  return true;
}

/** 删除后选中恢复当前；若当前不可用则取列表第一项。当前 Skill 不可删除。 */
export function nextSkillSelection(templates: Template[], removedId: string, activeId: string | null): string | null {
  const remaining = templates.filter((t) => t.id !== removedId);
  if (remaining.length === 0) return null;
  const active = remaining.find((t) => t.id === activeId) ?? remaining.find((t) => t.active);
  return (active ?? remaining[0]).id;
}

/** 重名时追加 (2)、(3)… */
export function uniqueSkillName(existing: string[], desired: string): string {
  const trimmed = desired.trim() || '导入的 Skill';
  if (!existing.includes(trimmed)) return trimmed;
  let n = 2;
  while (existing.includes(`${trimmed} (${n})`)) n += 1;
  return `${trimmed} (${n})`;
}

/** 解析文本 Skill：首行 name: 或文件名；正文 ≤18KB 且非空。 */
export function parseSkillImport(
  text: string,
  filename: string,
): { ok: true; draft: SkillDraft } | { ok: false; message: string } {
  if (!text || !text.trim()) return { ok: false, message: 'Skill 文件必须是非空 UTF-8 Markdown。' };
  if (utf8Bytes(text) > SKILL_BODY_MAX_BYTES) return { ok: false, message: '请选择不超过 18 KB 的文本 Skill 文件。' };
  const lines = text.replace(/^\uFEFF/, '').split(/\r?\n/);
  let name = filename.replace(/\.[^.]+$/, '').trim() || '导入的 Skill';
  let body = text.trim();
  const first = lines[0]?.trim() ?? '';
  const match = /^name\s*[:：]\s*(.+)$/i.exec(first);
  if (match) {
    name = match[1].trim() || name;
    body = lines.slice(1).join('\n').trim();
  }
  if (!body) return { ok: false, message: 'Skill 文件必须是非空 UTF-8 Markdown。' };
  if (utf8Bytes(body) > SKILL_BODY_MAX_BYTES) return { ok: false, message: '请选择不超过 18 KB 的文本 Skill 文件。' };
  return { ok: true, draft: { name: name.slice(0, SKILL_NAME_MAX), body } };
}

/** 有未保存修改时切换模板/新建/导入/切页/关闭需要询问。 */
export function needsDirtyConfirm(input: SkillDirtyInput, next: { type: 'select'; id: string } | { type: 'new' } | { type: 'close' }): boolean {
  if (!isSkillDirty(input)) return false;
  if (next.type === 'select' && next.id === input.selectedId && !input.editingNew) return false;
  return true;
}
