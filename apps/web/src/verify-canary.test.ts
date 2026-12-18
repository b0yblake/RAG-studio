import { expect, it } from 'vitest';

// Used by scripts/verify.ps1 self-test to prove that a failing web test turns
// the gate red. Passes unless RAG_VERIFY_CANARY=fail.
it('verify canary', () => {
  const requested: unknown = import.meta.env['RAG_VERIFY_CANARY'];
  expect(requested, 'deliberate failure requested by the verify.ps1 self-test').not.toBe('fail');
});
