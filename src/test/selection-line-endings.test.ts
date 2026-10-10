import { expect, it } from 'vitest';

it('DOM selections count Windows line endings as one newline each', () => {
  const textarea = document.createElement('textarea');
  textarea.value = 'First line.\r\n\r\nSecond phrase.';
  textarea.setSelectionRange(13, 19);
  expect(textarea.value.slice(textarea.selectionStart, textarea.selectionEnd)).toBe('Second');
});
