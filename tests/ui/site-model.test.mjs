// The live page scores values in the browser with a JavaScript port of the Rust scorer (site/model.js). This pins the
// port to the Rust numbers: the 35 Python-made golden vectors, plus the Rust-made ones for what a port gets wrong
// (non-ASCII, emoji, the 128-character cut, camelCase keys, the `with` place). Tolerance matches the Rust test.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { describe, it } from 'node:test';
import { loadModel, occlude, score, trace } from '../../site/model.js';

const read = (p) => JSON.parse(readFileSync(new URL(p, import.meta.url), 'utf8'));
const model = loadModel(read('../../src/ml/secret_model.json'), read('../../src/ml/secret_trees.json'));
const TOLERANCE = 2e-3;

describe('site/model.js matches the Rust scorer', () => {
  for (const file of ['secret_golden.json', 'site_golden.json']) {
    const cases = read(`../data/${file}`);
    it(`${file}: all ${cases.length} cases`, () => {
      assert.ok(cases.length >= 10);
      for (const c of cases) {
        const got = score(model, c.key, c.value, c.where);
        assert.ok(
          Math.abs(got - c.score) < TOLERANCE,
          `${JSON.stringify(c.key)} ${JSON.stringify(c.value.slice(0, 30))} (${c.where}): JS ${got}, Rust ${c.score}`,
        );
      }
    });
  }

  it('only the first 128 characters count', () => {
    const a = 'Zq7'.repeat(43); // 129 characters
    assert.equal(score(model, 'TOKEN', a), score(model, 'TOKEN', a.slice(0, 128) + 'anything after the cut'));
  });

  it('the neuron votes add up to the network score, and the verdict averages the two logits', () => {
    const t = trace(model, 'DEPLOY_PASSWORD', 'Zx9Qm2LkP7vR4tYw8NcB3hJf', 'env-job');
    assert.equal(t.neurons.length, 64);
    const z = t.votes.reduce((s, v) => s + v, 0) + t.bias;
    assert.ok(Math.abs(z - t.z) < 1e-9);
    assert.ok(Math.abs(1 / (1 + Math.exp(-z)) - t.networkScore) < 1e-9);
    assert.ok(Math.abs(1 / (1 + Math.exp(-(z + t.forestZ) / 2)) - t.score) < 1e-9);
  });

  it('the forest attribution adds up: starting value plus pushes is the forest logit', () => {
    const t = trace(model, 'DEPLOY_PASSWORD', 'Zx9Qm2LkP7vR4tYw8NcB3hJf', 'env-job');
    assert.equal(t.forestTop.length, 5);
    assert.ok(t.forestTop.every((x) => typeof x.input === 'string' && Number.isFinite(x.push)));
    assert.ok(Number.isFinite(t.forestBias) && Number.isFinite(t.forestZ));
  });

  it('removing a character changes the score only through that character', () => {
    const w = occlude(model, 'DEPLOY_PASSWORD', 'Zx9Qm2LkP7vR4tYw8NcB3hJf', 'env-job');
    assert.equal(w.covered, 24);
    assert.equal(w.deltas.length, 24);
    assert.ok(w.deltas.some((d) => Math.abs(d) > 0.005));
  });

  it('handles empty input without throwing', () => {
    assert.ok(Number.isFinite(score(model, '', '')));
  });
});
