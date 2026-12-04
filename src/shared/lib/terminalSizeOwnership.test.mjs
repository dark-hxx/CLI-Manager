import test from 'node:test';
import assert from 'node:assert/strict';
import {
  getVisibleDesktopViewportSize,
  hasFocusedDesktopViewport,
  registerDesktopViewport,
  hasVisibleDesktopViewport,
  notifyDesktopOwnershipChange,
  restoreDesktopViewportSize,
  subscribeDesktopOwnershipChanges,
} from './terminalSizeOwnership.ts';

test('visible layout owns size before output subscribe; hidden parser does not', () => {
  let visible = true;
  let restores = 0;
  const dispose = registerDesktopViewport('a', {
    visible: () => visible,
    restore: () => restores++,
    dimensions: () => ({ cols: 120, rows: 32 }),
  });
  assert.equal(hasVisibleDesktopViewport('a'), true);
  assert.deepEqual(getVisibleDesktopViewportSize('a'), { cols: 120, rows: 32 });
  restoreDesktopViewportSize('a');
  assert.equal(restores, 1);
  visible = false;
  assert.equal(hasVisibleDesktopViewport('a'), false);
  assert.equal(getVisibleDesktopViewportSize('a'), null);
  restoreDesktopViewportSize('a');
  assert.equal(restores, 1);
  visible = true;
  restoreDesktopViewportSize('a');
  assert.equal(restores, 2);
  dispose();
  assert.equal(hasVisibleDesktopViewport('a'), false);
});

test('overlapping layout cleanup cannot remove newer viewport or another session', () => {
  const viewport = { visible: () => true, restore() {}, dimensions: () => ({ cols: 80, rows: 24 }) };
  const old = registerDesktopViewport('a', viewport);
  const next = registerDesktopViewport('a', viewport);
  const other = registerDesktopViewport('b', viewport);
  old();
  assert.equal(hasVisibleDesktopViewport('a'), true);
  next();
  assert.equal(hasVisibleDesktopViewport('a'), false);
  assert.equal(hasVisibleDesktopViewport('b'), true);
  other();
});

test('focused ownership checks visible + focused and defaults missing focused predicate to true', () => {
  let visible = true;
  let focused = true;
  const disposeA = registerDesktopViewport('focus-a', {
    visible: () => visible,
    focused: () => visible && focused,
    restore() {},
    dimensions: () => ({ cols: 100, rows: 30 }),
  });
  const disposeB = registerDesktopViewport('focus-b', {
    visible: () => visible,
    restore() {},
    dimensions: () => ({ cols: 90, rows: 25 }),
  });
  assert.equal(hasFocusedDesktopViewport('focus-a'), true);
  assert.equal(hasFocusedDesktopViewport('focus-b'), true);
  focused = false;
  assert.equal(hasVisibleDesktopViewport('focus-a'), true);
  assert.equal(hasFocusedDesktopViewport('focus-a'), false);
  assert.equal(hasFocusedDesktopViewport('focus-b'), true);
  visible = false;
  assert.equal(hasFocusedDesktopViewport('focus-b'), false);
  disposeA();
  disposeB();
});

test('ownership change pub/sub delivers reasons until unsubscribed', () => {
  const seen = [];
  const unsubscribe = subscribeDesktopOwnershipChanges((reason) => seen.push(reason));
  notifyDesktopOwnershipChange('blur');
  notifyDesktopOwnershipChange('focus');
  notifyDesktopOwnershipChange('visibility');
  unsubscribe();
  notifyDesktopOwnershipChange('blur');
  assert.deepEqual(seen, ['blur', 'focus', 'visibility']);
});
