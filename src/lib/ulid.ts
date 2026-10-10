/**
 * Minimal ULID generation for client-side ids on upsert payloads.
 * Crockford base32, 48-bit timestamp + 80 bits of randomness, matching the
 * `ulid` crate's default representation used by byron-core.
 */

const ENCODING = '0123456789ABCDEFGHJKMNPQRSTVWXYZ' as const;

let randomSource: (bytes: number) => Uint8Array = (bytes) => crypto.getRandomValues(new Uint8Array(bytes));

/** Test seam: replace the randomness source. */
export function setRandomSource(source: (bytes: number) => Uint8Array): void {
  randomSource = source;
}

/** Encode `value` (0 <= value < 2^(5*length)) into exactly `length` Crockford chars. */
function encodeBits(value: number, length: number): string {
  let out = '';
  const v = BigInt(value);
  for (let i = length - 1; i >= 0; i--) {
    const index = Number((v >> BigInt(i * 5)) & 31n);
    out += ENCODING[index];
  }
  return out;
}

function encodeTime(time: number, length: number): string {
  return encodeBits(time, length);
}

function encodeRandom(bytes: Uint8Array, length: number): string {
  // 80 bits of randomness = 16 chars of 5 bits each (last char drops 2 bits).
  let out = '';
  let byteIndex = 0;
  let bitBuffer = 0;
  let bitCount = 0;
  for (let i = 0; i < length; i++) {
    while (bitCount < 5) {
      bitBuffer = (bitBuffer << 8) | (bytes[byteIndex] ?? 0);
      byteIndex += 1;
      bitCount += 8;
    }
    const index = (bitBuffer >> (bitCount - 5)) & 31;
    bitCount -= 5;
    out += ENCODING[index];
  }
  return out;
}

export function ulid(time: number = Date.now()): string {
  const randomness = randomSource(10);
  return encodeTime(time, 10) + encodeRandom(randomness, 16);
}
