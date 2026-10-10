import { afterEach, describe, expect, it } from 'vitest';
import { setRandomSource, ulid } from './ulid';

afterEach(() => {
  setRandomSource((bytes) => crypto.getRandomValues(new Uint8Array(bytes)));
});

describe('ulid', () => {
  it('is 26 uppercase Crockford-base32 chars', () => {
    const id = ulid();
    expect(id).toMatch(/^[0-9ABCDEFGHJKMNPQRSTVWXYZ]{26}$/);
  });

  it('encodes the given time in the first 10 chars', () => {
    const fixedRandom = () => new Uint8Array(10).fill(0);
    setRandomSource(fixedRandom);
    const a = ulid(1_000_000);
    const b = ulid(1_000_000);
    expect(a).toBe(b);
    const later = ulid(1_000_001);
    expect(later > a).toBe(true);
  });

  it('differs across calls with real randomness', () => {
    expect(ulid(1)).not.toBe(ulid(1));
  });

  it('does not use I, L, O or U', () => {
    for (let i = 0; i < 50; i++) {
      expect(ulid()).not.toMatch(/[ILOU]/);
    }
  });
});
