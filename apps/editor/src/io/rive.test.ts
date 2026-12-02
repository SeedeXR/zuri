import assert from 'node:assert/strict';
import { test } from 'node:test';
import { asksRiveBlend } from './rive.ts';

test('a Rive file is asked about its blend only where its blend states would blend otherwise', () => {
  const blended = "blend states (Rive mixes each animation into what the frame before left, so a blend settles elsewhere than Zuri's even mix: `zuri import --rive-blend` has Rive's, and the editor asks) (2)";
  assert.equal(asksRiveBlend('Hero.RIV', [blended]), true);
  assert.equal(asksRiveBlend('hero.riv', ['fonts that no text that is drawn is in']), false);
  assert.equal(asksRiveBlend('wave.lottie', [blended]), false);
});
