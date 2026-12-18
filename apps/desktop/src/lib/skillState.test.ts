import { describe, expect, it } from 'vitest';
import type { Template } from '@/api/contracts';
import {
  canSaveSkill,
  deriveSkillState,
  emptySkillDraft,
  isSkillDirty,
  needsDirtyConfirm,
  nextSkillSelection,
  parseSkillImport,
  skillDraftFrom,
  uniqueSkillName,
  validateSkillDraft,
} from '@/lib/skillState';

const templates: Template[] = [
  { id: 'skill-general', name: '通用', body: '默认纪要结构', revision: 2, active: true },
  { id: 'skill-simple', name: '简单', body: '只列要点', revision: 1, active: false },
  { id: 'skill-complete', name: '完整', body: '完整结构', revision: 3, active: false },
];

const active = templates[0];
const simple = templates[1];

describe('Skill 六态与脏状态', () => {
  it('当前未改 / 仅选中未改 / 正在新建', () => {
    expect(
      deriveSkillState({
        editingNew: false,
        draft: skillDraftFrom(active),
        templates,
        selectedId: active.id,
        saveError: null,
        deleteConfirm: false,
      }),
    ).toBe('current-clean');

    expect(
      deriveSkillState({
        editingNew: false,
        draft: skillDraftFrom(simple),
        templates,
        selectedId: simple.id,
        saveError: null,
        deleteConfirm: false,
      }),
    ).toBe('selected-clean');

    expect(
      deriveSkillState({
        editingNew: true,
        draft: emptySkillDraft(),
        templates,
        selectedId: null,
        saveError: null,
        deleteConfirm: false,
      }),
    ).toBe('new');
  });

  it('已修改、保存失败、删除确认优先级', () => {
    const dirtyDraft = { name: '通用', body: '我改过的正文' };
    expect(
      deriveSkillState({
        editingNew: false,
        draft: dirtyDraft,
        templates,
        selectedId: active.id,
        saveError: null,
        deleteConfirm: false,
      }),
    ).toBe('dirty');

    expect(
      deriveSkillState({
        editingNew: false,
        draft: dirtyDraft,
        templates,
        selectedId: active.id,
        saveError: '保存失败',
        deleteConfirm: false,
      }),
    ).toBe('save-failed');

    expect(
      deriveSkillState({
        editingNew: false,
        draft: dirtyDraft,
        templates,
        selectedId: active.id,
        saveError: '保存失败',
        deleteConfirm: true,
      }),
    ).toBe('delete-confirm');
  });

  it('isSkillDirty：新建空草稿不算脏；改名称或正文才算；当前与选中独立', () => {
    expect(isSkillDirty({ editingNew: true, draft: emptySkillDraft(), templates, selectedId: null })).toBe(false);
    expect(isSkillDirty({ editingNew: true, draft: { name: '新建 Skill', body: '' }, templates, selectedId: null })).toBe(true);
    expect(isSkillDirty({ editingNew: false, draft: skillDraftFrom(simple), templates, selectedId: simple.id })).toBe(false);
    expect(isSkillDirty({ editingNew: false, draft: { name: '简单', body: '另写' }, templates, selectedId: simple.id })).toBe(true);
    // 当前 Skill 处于当前使用中，但选中另一个未改时仍只是“仅选中未改”。
    expect(isSkillDirty({ editingNew: false, draft: skillDraftFrom(active), templates, selectedId: simple.id })).toBe(true);
  });

  it('切换 / 新建 / 关闭前的脏值确认', () => {
    const clean = { editingNew: false, draft: skillDraftFrom(simple), templates, selectedId: simple.id };
    expect(needsDirtyConfirm(clean, { type: 'select', id: active.id })).toBe(false);
    expect(needsDirtyConfirm(clean, { type: 'new' })).toBe(false);
    expect(needsDirtyConfirm(clean, { type: 'close' })).toBe(false);

    const dirty = { editingNew: false, draft: { name: '简单', body: '改过' }, templates, selectedId: simple.id };
    expect(needsDirtyConfirm(dirty, { type: 'select', id: active.id })).toBe(true);
    expect(needsDirtyConfirm(dirty, { type: 'select', id: simple.id })).toBe(false);
    expect(needsDirtyConfirm(dirty, { type: 'new' })).toBe(true);
    expect(needsDirtyConfirm(dirty, { type: 'close' })).toBe(true);

    const newDirty = { editingNew: true, draft: { name: '', body: '草稿' }, templates, selectedId: null };
    expect(needsDirtyConfirm(newDirty, { type: 'select', id: active.id })).toBe(true);
  });
});

describe('Skill 校验与保存', () => {
  it('名称 1–60 单行、正文非空且不超过 18 KB', () => {
    expect(validateSkillDraft({ name: '我的模板', body: '内容' }).ok).toBe(true);
    expect(validateSkillDraft({ name: '', body: '内容' }).nameError).toBe('请输入 1–60 字的 Skill 名称。');
    expect(validateSkillDraft({ name: '名'.repeat(61), body: '内容' }).nameError).toBe('请输入 1–60 字的 Skill 名称。');
    expect(validateSkillDraft({ name: '我的\n模板', body: '内容' }).nameError).toBe('请输入 1–60 字的 Skill 名称。');
    expect(validateSkillDraft({ name: '我的模板', body: '   ' }).bodyError).toBe('正文不能为空。');
    expect(validateSkillDraft({ name: '我的模板', body: '字'.repeat(18001) }).bodyError).toBe('正文不能超过 18 KB。');
    expect(validateSkillDraft({ name: '我的模板', body: '字'.repeat(18000) }).ok).toBe(false); // UTF-8 每字 3 字节
    expect(validateSkillDraft({ name: '我的模板', body: 'a'.repeat(18000) }).ok).toBe(true);
  });

  it('canSaveSkill：新建需有效内容；现有仅在有修改且合法时可保存', () => {
    expect(canSaveSkill({ draft: emptySkillDraft(), editingNew: true, templates, selectedId: null, saving: false })).toBe(false);
    expect(canSaveSkill({ draft: { name: '新 Skill', body: '正文' }, editingNew: true, templates, selectedId: null, saving: false })).toBe(true);
    expect(canSaveSkill({ draft: skillDraftFrom(active), editingNew: false, templates, selectedId: active.id, saving: false })).toBe(false);
    expect(
      canSaveSkill({ draft: { name: '通用', body: '被改过' }, editingNew: false, templates, selectedId: active.id, saving: false }),
    ).toBe(true);
    expect(
      canSaveSkill({ draft: { name: '通用', body: '被改过' }, editingNew: false, templates, selectedId: active.id, saving: true }),
    ).toBe(false);
    expect(
      canSaveSkill({ draft: { name: '', body: '被改过' }, editingNew: false, templates, selectedId: active.id, saving: false }),
    ).toBe(false);
  });

  it('删除后的选中回退：优先当前，其次第一项', () => {
    expect(nextSkillSelection(templates, 'skill-general', 'skill-general')).toBe('skill-simple');
    expect(nextSkillSelection(templates, 'skill-simple', 'skill-general')).toBe('skill-general');
    expect(nextSkillSelection(templates, 'skill-general', null)).toBe('skill-simple');
    expect(nextSkillSelection([templates[0]], 'skill-general', 'skill-general')).toBeNull();
  });
});

describe('新建 / 导入草稿', () => {
  it('重名自动追加 (2)、(3)…', () => {
    expect(uniqueSkillName(['通用', '简单'], '通用')).toBe('通用 (2)');
    expect(uniqueSkillName(['通用', '通用 (2)'], '通用')).toBe('通用 (3)');
    expect(uniqueSkillName(['通用'], '新模板')).toBe('新模板');
    expect(uniqueSkillName([], '   ')).toBe('导入的 Skill');
  });

  it('解析 name: 首行的文本 Skill；无 name 时用文件名；空文件 / 超长报错', () => {
    const parsed = parseSkillImport('name: 周会模板\n## 摘要\n- 要点', '周会.md');
    expect(parsed).toEqual({ ok: true, draft: { name: '周会模板', body: '## 摘要\n- 要点' } });
    const byFile = parseSkillImport('# 标题\n正文', '客户访谈.md');
    expect(byFile).toEqual({ ok: true, draft: { name: '客户访谈', body: '# 标题\n正文' } });
    expect(parseSkillImport('', 'a.md')).toMatchObject({ ok: false });
    expect(parseSkillImport('name: 只有名字', 'a.md')).toMatchObject({ ok: false });
    expect(parseSkillImport('x'.repeat(18001), 'a.md')).toMatchObject({ ok: false });
  });
});
