import { describe, expect, it } from 'vitest';
import {
  digitTargetFor,
  duplicateSpeaker,
  keycapForTarget,
  monogramFor,
  planRename,
  runSegmentIds,
  speakerColor,
  speakerTargets,
  validateSpeakerName,
} from '@/lib/speaker';
import { SAMPLE_SEGMENTS, SAMPLE_SPEAKERS } from '@/test/fixtures';

const lin = SAMPLE_SPEAKERS[0];

describe('说话人浮层目标与范围', () => {
  it('目标列表排除当前说话人，待确认排最后且当前为待确认时不显示', () => {
    const fromLin = speakerTargets(SAMPLE_SPEAKERS, 'spk-lin');
    expect(fromLin.map((t) => [t.kind, t.id, t.name, t.index])).toEqual([
      ['speaker', 'spk-xu', '许宁', 0],
      ['unconfirmed', null, '待确认', 1],
    ]);
    expect(keycapForTarget(fromLin[0])).toBe('1');
    expect(keycapForTarget(fromLin[1])).toBe('0');

    const fromUnconfirmed = speakerTargets(SAMPLE_SPEAKERS, null);
    expect(fromUnconfirmed.map((t) => t.kind)).toEqual(['speaker', 'speaker']);
    expect(fromUnconfirmed.some((t) => t.kind === 'unconfirmed')).toBe(false);
  });

  it('数字键：1–9 对应展示顺序，0=待确认；输入框聚焦 / 组字时不生效', () => {
    const targets = speakerTargets(SAMPLE_SPEAKERS, 'spk-lin');
    expect(digitTargetFor('1', targets)?.id).toBe('spk-xu');
    expect(digitTargetFor('0', targets)).toEqual({ kind: 'unconfirmed', id: null, name: '待确认', index: 1 });
    expect(digitTargetFor('2', targets)).toBeNull();
    expect(digitTargetFor('9', targets)).toBeNull();
    expect(digitTargetFor('1', targets, { inputFocused: true })).toBeNull();
    expect(digitTargetFor('1', targets, { composing: true })).toBeNull();
    expect(digitTargetFor('a', targets)).toBeNull();
  });

  it('改名范围：全部 N 段 / 只改这一段；重名默认合并并说明', () => {
    const all = planRename({ cleanName: '林晨晨', scope: 'all', current: lin, speakers: SAMPLE_SPEAKERS, segmentId: 'seg-3' });
    expect(all).toEqual({ type: 'rename', speakerId: 'spk-lin', name: '林晨晨' });

    const allDup = planRename({ cleanName: '许宁', scope: 'all', current: lin, speakers: SAMPLE_SPEAKERS, segmentId: 'seg-3' });
    expect(allDup).toEqual({ type: 'merge', from: 'spk-lin', to: 'spk-xu' });

    const oneDup = planRename({ cleanName: '许宁', scope: 'one', current: lin, speakers: SAMPLE_SPEAKERS, segmentId: 'seg-3' });
    expect(oneDup).toEqual({ type: 'assign', segmentIds: ['seg-3'], speakerId: 'spk-xu' });

    const oneNew = planRename({ cleanName: '林小晨', scope: 'one', current: lin, speakers: SAMPLE_SPEAKERS, segmentId: 'seg-3' });
    expect(oneNew).toEqual({ type: 'create', name: '林小晨', segmentId: 'seg-3' });

    expect(planRename({ cleanName: '   ', scope: 'one', current: lin, speakers: SAMPLE_SPEAKERS, segmentId: 'seg-3' })).toEqual({ type: 'noop' });
    expect(planRename({ cleanName: '林晨', scope: 'all', current: lin, speakers: SAMPLE_SPEAKERS, segmentId: 'seg-3' })).toEqual({ type: 'noop' });
    expect(planRename({ cleanName: '林晨晨', scope: 'all', current: null, speakers: SAMPLE_SPEAKERS, segmentId: 'seg-3' })).toEqual({ type: 'noop' });
  });

  it('“连同后面 N 段”跟随连续同一说话人', () => {
    expect(runSegmentIds(SAMPLE_SEGMENTS, 'seg-3', false)).toEqual({ ids: ['seg-3'], following: 0 });
    expect(runSegmentIds(SAMPLE_SEGMENTS, 'seg-3', true)).toEqual({ ids: ['seg-3', 'seg-4', 'seg-5'], following: 2 });
    expect(runSegmentIds(SAMPLE_SEGMENTS, 'seg-7', true)).toEqual({ ids: ['seg-7', 'seg-8'], following: 1 });
    expect(runSegmentIds(SAMPLE_SEGMENTS, 'seg-2', true)).toEqual({ ids: ['seg-2'], following: 0 });
    expect(runSegmentIds(SAMPLE_SEGMENTS, 'missing', true)).toEqual({ ids: [], following: 0 });
  });

  it('名称校验 1–60 单行；重名检测排除当前人', () => {
    expect(validateSpeakerName('林晨')).toBeNull();
    expect(validateSpeakerName('   ')).toBeTruthy();
    expect(validateSpeakerName('林\n晨')).toBeTruthy();
    expect(validateSpeakerName('林'.repeat(61))).toBeTruthy();
    expect(validateSpeakerName('林'.repeat(60))).toBeNull();
    expect(duplicateSpeaker(SAMPLE_SPEAKERS, '许宁', 'spk-lin')?.id).toBe('spk-xu');
    expect(duplicateSpeaker(SAMPLE_SPEAKERS, '林晨', 'spk-lin')).toBeNull();
  });

  it('头像字符与配色稳定', () => {
    expect(monogramFor('林晨', 'spk-lin')).toBe('林');
    expect(monogramFor('待确认', null)).toBe('?');
    expect(monogramFor('说话人 12', 'spk-12')).toBe('12');
    expect(speakerColor(SAMPLE_SPEAKERS, 'spk-lin')).toBe('#457DDB');
    expect(speakerColor(SAMPLE_SPEAKERS, 'spk-xu')).toBe('#DB7838');
    expect(speakerColor(SAMPLE_SPEAKERS, null)).toBe('#8A8D93');
  });
});
