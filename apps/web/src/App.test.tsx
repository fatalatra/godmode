import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { App } from './App';

describe('App smoke UI', () => {
  it('renders the document-first shell with primary regions', () => {
    render(<App />);

    expect(screen.queryByText('local fixture')).not.toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'Thread' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('tab', { name: 'Editor' })).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'Diff' })).toBeInTheDocument();
    expect(screen.getByText('Checks → bottom')).toBeInTheDocument();
    expect(screen.getByText('Evidence → inspector')).toBeInTheDocument();
    expect(screen.getByLabelText('Task composer')).toBeInTheDocument();
    expect(screen.queryByLabelText('Bottom console')).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Contextual inspector')).not.toBeInTheDocument();
  });

  it('composer send transitions the visible state row to streaming', () => {
    render(<App />);
    const input = screen.getByPlaceholderText(/ask, steer, or attach context/i);
    fireEvent.change(input, { target: { value: 'Run a local fixture turn' } });
    fireEvent.click(screen.getByRole('button', { name: /send/i }));

    expect(screen.getAllByText(/streaming/i).length).toBeGreaterThan(0);
    expect(screen.getAllByRole('button', { name: /stop/i }).length).toBeGreaterThan(0);
  });
});
