/**
 * Explicit thread/fact choices for selection markers (#100). The selects
 * send what the author picked — the backend refuses dangling choices.
 */
import { fireEvent, render, screen } from '@testing-library/react';
import { useState } from 'react';
import { describe, expect, it } from 'vitest';
import { MarkerLinkFields, type MarkerLinkValue } from './MarkerLinkFields';
import { emptySnapshot, makeFact, makeThread } from '../test/fixtures';

const SNAPSHOT = emptySnapshot({
  entities: [{ id: 'E1', kind: 'character', canonical: 'Idris', notes: '' }],
  threads: [makeThread({ id: 'T1', title: 'Repair arc', status: 'open' })],
  facts: [
    makeFact({
      id: 'F1',
      subject: 'E1',
      predicate: 'status',
      object: { literal: 'grounded' },
      true_from: { book: 1, chapter: 1, scene: 0 },
      revealed_at: { book: 1, chapter: 1, scene: 0 },
    }),
  ],
});

function Harness({
  onLog,
  initial = { thread: '', fact: '' },
}: {
  onLog(value: MarkerLinkValue): void;
  initial?: MarkerLinkValue;
}) {
  const [value, setValue] = useState<MarkerLinkValue>(initial);
  return (
    <MarkerLinkFields
      snapshot={SNAPSHOT}
      thread={value.thread}
      fact={value.fact}
      onChange={(next) => {
        setValue(next);
        onLog(next);
      }}
    />
  );
}

describe('MarkerLinkFields', () => {
  it('sends explicitly chosen thread and fact ids', () => {
    const changes: MarkerLinkValue[] = [];
    render(<Harness onLog={(value) => changes.push(value)} />);
    fireEvent.change(screen.getByLabelText(/marker thread/i), { target: { value: 'T1' } });
    fireEvent.change(screen.getByLabelText(/marker fact/i), { target: { value: 'F1' } });
    expect(changes).toEqual([
      { thread: 'T1', fact: '' },
      { thread: 'T1', fact: 'F1' },
    ]);
    const threadSelect = screen.getByLabelText(/marker thread/i) as HTMLSelectElement;
    const factSelect = screen.getByLabelText(/marker fact/i) as HTMLSelectElement;
    expect(
      Array.from(threadSelect.options).map((o) => o.textContent),
    ).toContain('Repair arc');
    expect(Array.from(factSelect.options).map((o) => o.textContent)).toContain(
      'status: grounded',
    );
  });

  it('clears a link back to no link', () => {
    const changes: MarkerLinkValue[] = [];
    render(<Harness initial={{ thread: 'T1', fact: 'F1' }} onLog={(value) => changes.push(value)} />);
    expect((screen.getByLabelText(/marker thread/i) as HTMLSelectElement).value).toBe('T1');
    fireEvent.change(screen.getByLabelText(/marker thread/i), { target: { value: '' } });
    expect(changes[0]).toEqual({ thread: '', fact: 'F1' });
  });
});
