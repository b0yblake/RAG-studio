import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Outcome } from './api.ts';
import { Connections } from './Connections.tsx';
import type { Binding, ChannelsInfo, ConnectionsClient, IssuedPairing, Pairing } from './connectionsApi.ts';
import type { ProjectSummary } from './session.ts';
import { err, network, ok } from './testFakes.ts';

const P1: ProjectSummary = { id: 'p1', name: 'Thanh toán', role: 'editor' };
const P2: ProjectSummary = { id: 'p2', name: 'Kho vận', role: 'project_admin' };
const POLL = 20;

afterEach(cleanup);

const ISSUED: IssuedPairing = {
  id: 'pr1',
  code: 'AB2CD-3EF4G',
  project_id: 'p1',
  channel: 'internal',
  device_label: 'Laptop B',
  expires_at: '2026-12-19T10:05:00Z',
  hub_url: 'https://hub.lab.internal:8443',
};

function pairing(state: Pairing['state'], over: Partial<Pairing> = {}): Pairing {
  return {
    id: 'pr1',
    project_id: 'p1',
    channel: 'internal',
    device_label: 'Laptop B',
    state,
    device_name: state === 'issued' ? null : 'B-PC',
    claim_peer: state === 'issued' ? null : '10.0.0.7',
    expires_at: ISSUED.expires_at,
    binding_id: null,
    ...over,
  };
}

function binding(over: Partial<Binding> & { id: string }): Binding {
  return {
    project_id: 'p1',
    project_name: 'Thanh toán',
    channel: 'internal',
    device_label: 'Laptop B',
    device_name: 'B-PC',
    status: 'active',
    created_at: '2026-12-19T10:00:00Z',
    expires_at: '2027-01-18T10:00:00Z',
    last_used_at: null,
    revoked_at: null,
    ...over,
  };
}

const CLOSED: ChannelsInfo = { channels: [], available: ['claude_cloud', 'chatgpt'] };

function fake(over: Partial<ConnectionsClient> = {}): ConnectionsClient {
  return {
    issue: () => Promise.resolve(network()),
    pairing: () => Promise.resolve(network()),
    confirm: () => Promise.resolve(network()),
    cancel: () => Promise.resolve(network()),
    bindings: () => Promise.resolve(ok<Binding[]>([])),
    revoke: () => Promise.resolve(network()),
    channels: () => Promise.resolve(ok(CLOSED)),
    setChannels: () => Promise.resolve(network()),
    ...over,
  };
}

function typeLabel(text: string) {
  fireEvent.change(screen.getByTestId('pair-label'), { target: { value: text } });
}

describe('Connections', () => {
  it('pairs a device: code once, Hub address, confirmation of the claiming device, then the device list', async () => {
    const states: Pairing[] = [pairing('issued'), pairing('claimed'), pairing('claimed')];
    let confirmed = false;
    const issue = vi.fn(() => Promise.resolve(ok(ISSUED)));
    const confirm = vi.fn(() => {
      confirmed = true;
      return Promise.resolve(ok(binding({ id: 'b1', status: 'pending' })));
    });
    const bindings = vi.fn(() =>
      Promise.resolve(ok<Binding[]>(confirmed ? [binding({ id: 'b1', status: 'active' })] : [])),
    );
    const client = fake({
      issue,
      confirm,
      bindings,
      pairing: () =>
        Promise.resolve(ok(confirmed ? pairing('completed', { binding_id: 'b1' }) : (states.shift() ?? pairing('claimed')))),
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    await screen.findByTestId('device-empty');

    typeLabel('Laptop B');
    fireEvent.click(screen.getByRole('button', { name: 'Tạo mã ghép' }));
    expect((await screen.findByTestId('pairing-code')).textContent).toBe('AB2CD-3EF4G');
    expect(issue).toHaveBeenCalledWith('p1', 'internal', 'Laptop B');
    expect(screen.getByTestId('pairing-hub').textContent).toBe('https://hub.lab.internal:8443');
    // The command names the Hub, the project and the device; never the code.
    const command = screen.getByTestId('pairing-command').textContent;
    expect(command).toContain('--hub https://hub.lab.internal:8443');
    expect(command).toContain('--project p1');
    expect(command).not.toContain('AB2CD');
    expect(command.replace('-', '')).not.toContain('AB2CD3EF4G');
    // No confirmation before a device claimed the code.
    expect(screen.queryByRole('button', { name: 'Xác nhận thiết bị' })).toBeNull();

    // The device claimed it: the person sees its name and address first.
    const claimed = await screen.findByTestId('pairing-claimed');
    expect(within(claimed).getByTestId('claimed-name').textContent).toBe('B-PC');
    expect(within(claimed).getByTestId('claimed-peer').textContent).toBe('10.0.0.7');
    fireEvent.click(screen.getByRole('button', { name: 'Xác nhận thiết bị' }));
    await waitFor(() => {
      expect(confirm).toHaveBeenCalledWith('pr1', 'p1');
    });

    // Completed: the code is gone from the page, the device is listed.
    expect((await screen.findByTestId('pairing-done')).textContent).toContain('Laptop B');
    expect(screen.queryByTestId('pairing-code')).toBeNull();
    expect(document.body.textContent).not.toContain('AB2CD');
    await waitFor(() => {
      expect(screen.getAllByTestId('device-row').map((row) => row.getAttribute('data-status'))).toEqual(['active']);
    });
  });

  it('drops the code when it expires and offers a new one', async () => {
    const client = fake({
      issue: () => Promise.resolve(ok(ISSUED)),
      pairing: () => Promise.resolve(ok(pairing('expired'))),
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    typeLabel('Laptop B');
    fireEvent.click(await screen.findByRole('button', { name: 'Tạo mã ghép' }));
    await screen.findByTestId('pairing-code');
    expect((await screen.findByTestId('pairing-ended')).textContent).toContain('hết hạn');
    expect(screen.queryByTestId('pairing-code')).toBeNull();
    expect(screen.getByRole('button', { name: 'Tạo mã ghép' })).toBeTruthy();
  });

  it('explains a refused confirmation and shows the pairing closed', async () => {
    let refused = false;
    const client = fake({
      issue: () => Promise.resolve(ok(ISSUED)),
      pairing: () => Promise.resolve(ok(refused ? pairing('cancelled') : pairing('claimed'))),
      confirm: () => {
        refused = true;
        return Promise.resolve(err<Binding>(409, 'project_mismatch'));
      },
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    typeLabel('Laptop B');
    fireEvent.click(await screen.findByRole('button', { name: 'Tạo mã ghép' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Xác nhận thiết bị' }));
    expect((await screen.findByTestId('pair-error')).textContent).toContain('project khác');
    expect((await screen.findByTestId('pairing-ended')).textContent).toContain('hủy');
    expect(screen.queryByTestId('pairing-code')).toBeNull();
  });

  it('cancels an open pairing', async () => {
    const cancel = vi.fn(() => Promise.resolve(ok(pairing('cancelled'))));
    const client = fake({
      issue: () => Promise.resolve(ok(ISSUED)),
      pairing: () => Promise.resolve(ok(pairing('issued'))),
      cancel,
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    typeLabel('Laptop B');
    fireEvent.click(await screen.findByRole('button', { name: 'Tạo mã ghép' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Hủy ghép' }));
    await screen.findByTestId('pairing-ended');
    expect(cancel).toHaveBeenCalledWith('pr1');
    expect(screen.queryByTestId('pairing-code')).toBeNull();
  });

  // V06: a poll sent before an action can answer after it. The reply is
  // held and delivered right after the action's own update, before React
  // renders again and stops the poll; later polls never answer, so nothing
  // heals a page that went back.
  function lateReply(after: () => Pairing) {
    let deliver: ((reply: Outcome<Pairing>) => void) | null = null;
    let delivered = false;
    let polls = 0;
    const pairingCall = (first: Pairing | null) => () => {
      polls += 1;
      if (polls === 1 && first !== null) return Promise.resolve(ok(first));
      if (deliver === null) {
        return new Promise<Outcome<Pairing>>((resolve) => {
          deliver = resolve;
        });
      }
      return new Promise<Outcome<Pairing>>(() => undefined);
    };
    const thenDeliver = <T,>(reply: T): T => {
      queueMicrotask(() => {
        queueMicrotask(() => {
          queueMicrotask(() => {
            deliver?.(ok(after()));
            delivered = true;
          });
        });
      });
      return reply;
    };
    return { pairingCall, thenDeliver, held: () => deliver !== null, delivered: () => delivered };
  }

  it('keeps a cancelled pairing ended when an earlier poll reply lands after Cancel', async () => {
    const late = lateReply(() => pairing('issued'));
    const client = fake({
      issue: () => Promise.resolve(ok(ISSUED)),
      pairing: late.pairingCall(null),
      cancel: () => Promise.resolve(ok(pairing('cancelled'))).then(late.thenDeliver),
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    typeLabel('Laptop B');
    fireEvent.click(await screen.findByRole('button', { name: 'Tạo mã ghép' }));
    await waitFor(() => {
      expect(late.held()).toBe(true);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Hủy ghép' }));
    await waitFor(() => {
      expect(late.delivered()).toBe(true);
    });
    await new Promise((resolve) => setTimeout(resolve, POLL * 5));
    expect(screen.getByTestId('pairing').getAttribute('data-state')).toBe('cancelled');
    expect(screen.queryByTestId('pairing-ended')).not.toBeNull();
    expect(screen.queryByTestId('pairing-code')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Hủy ghép' })).toBeNull();
  });

  it('keeps the end it saw first when a late reply names another end', async () => {
    const late = lateReply(() => pairing('expired'));
    const client = fake({
      issue: () => Promise.resolve(ok(ISSUED)),
      pairing: late.pairingCall(null),
      cancel: () => Promise.resolve(ok(pairing('cancelled'))).then(late.thenDeliver),
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    typeLabel('Laptop B');
    fireEvent.click(await screen.findByRole('button', { name: 'Tạo mã ghép' }));
    await waitFor(() => {
      expect(late.held()).toBe(true);
    });
    fireEvent.click(screen.getByRole('button', { name: 'Hủy ghép' }));
    await waitFor(() => {
      expect(late.delivered()).toBe(true);
    });
    await new Promise((resolve) => setTimeout(resolve, POLL * 5));
    expect(screen.getByTestId('pairing').getAttribute('data-state')).toBe('cancelled');
  });

  it('never brings the confirm button back when an earlier poll reply lands after Confirm', async () => {
    const late = lateReply(() => pairing('claimed'));
    const confirm = vi.fn(() =>
      Promise.resolve(ok(binding({ id: 'b1', status: 'pending' }))).then(late.thenDeliver),
    );
    const client = fake({
      issue: () => Promise.resolve(ok(ISSUED)),
      pairing: late.pairingCall(pairing('claimed')),
      confirm,
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    typeLabel('Laptop B');
    fireEvent.click(await screen.findByRole('button', { name: 'Tạo mã ghép' }));
    const confirmButton = await screen.findByRole('button', { name: 'Xác nhận thiết bị' });
    await waitFor(() => {
      expect(late.held()).toBe(true);
    });
    fireEvent.click(confirmButton);
    await waitFor(() => {
      expect(late.delivered()).toBe(true);
    });
    await new Promise((resolve) => setTimeout(resolve, POLL * 5));
    expect(confirm).toHaveBeenCalledTimes(1);
    expect(screen.getByTestId('pairing').getAttribute('data-state')).toBe('confirmed');
    expect(screen.queryByRole('button', { name: 'Xác nhận thiết bị' })).toBeNull();
  });

  it('offers Claude cloud only when the project opened it, and never ChatGPT', async () => {
    const options = () =>
      Array.from(screen.getByTestId('pair-channel').querySelectorAll('option')).map((o) => o.getAttribute('value'));
    const closed = render(<Connections client={fake()} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    await screen.findByTestId('device-empty');
    expect(options()).toEqual(['internal']);
    closed.unmount();

    const issue = vi.fn(() => Promise.resolve(ok({ ...ISSUED, channel: 'claude_cloud' })));
    const open = fake({
      channels: () => Promise.resolve(ok({ channels: ['claude_cloud', 'chatgpt'], available: CLOSED.available })),
      issue,
    });
    render(<Connections client={open} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    await waitFor(() => {
      expect(options()).toEqual(['internal', 'claude_cloud']);
    });
    fireEvent.change(screen.getByTestId('pair-channel'), { target: { value: 'claude_cloud' } });
    typeLabel('Cloud B');
    fireEvent.click(screen.getByRole('button', { name: 'Tạo mã ghép' }));
    await waitFor(() => {
      expect(issue).toHaveBeenCalledWith('p1', 'claude_cloud', 'Cloud B');
    });
  });

  it('shows why a code was refused and hands a lost session back', async () => {
    const lost = vi.fn();
    const outcomes: Outcome<IssuedPairing>[] = [err(429, 'rate_limited'), err(401, 'unauthenticated')];
    const client = fake({ issue: () => Promise.resolve(outcomes.shift() ?? network()) });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={lost} />);
    typeLabel('Laptop B');
    fireEvent.click(await screen.findByRole('button', { name: 'Tạo mã ghép' }));
    expect((await screen.findByTestId('pair-error')).textContent).toContain('quá nhiều mã');
    fireEvent.click(screen.getByRole('button', { name: 'Tạo mã ghép' }));
    await waitFor(() => {
      expect(lost).toHaveBeenCalled();
    });
  });

  it('revokes one device and reloads the list', async () => {
    let revoked = false;
    const revoke = vi.fn(() => {
      revoked = true;
      return Promise.resolve(ok(binding({ id: 'b1', status: 'revoked' })));
    });
    const client = fake({
      bindings: () =>
        Promise.resolve(
          ok([
            binding({ id: 'b1', status: revoked ? 'revoked' : 'active' }),
            binding({ id: 'b2', device_label: 'Desktop B', device_name: 'B-DESK' }),
          ]),
        ),
      revoke,
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    await waitFor(() => {
      expect(screen.getAllByRole('button', { name: 'Thu hồi' })).toHaveLength(2);
    });
    const first = screen.getAllByRole('button', { name: 'Thu hồi' })[0];
    if (first === undefined) throw new Error('no revoke button');
    fireEvent.click(first);
    await waitFor(() => {
      expect(screen.getAllByTestId('device-row').map((row) => row.getAttribute('data-status'))).toEqual([
        'revoked',
        'active',
      ]);
    });
    expect(revoke).toHaveBeenCalledWith('b1');
    expect(screen.getAllByRole('button', { name: 'Thu hồi' })).toHaveLength(1);
  });

  it('lets only a project admin open cloud channels', async () => {
    const setChannels = vi.fn((_project: string, channels: string[]) =>
      Promise.resolve(ok<ChannelsInfo>({ channels, available: CLOSED.available })),
    );
    const client = fake({ setChannels });
    const editor = render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    await screen.findByTestId('device-empty');
    expect(screen.queryByTestId('project-channels')).toBeNull();
    editor.unmount();

    render(<Connections client={client} projects={[P2]} pollMs={POLL} onSessionLost={vi.fn()} />);
    const form = await screen.findByTestId('project-channels');
    const boxes = within(form).getAllByRole('checkbox');
    expect(boxes.map((box) => (box as HTMLInputElement).checked)).toEqual([false, false]);
    const cloud = within(form).getByLabelText('Claude cloud');
    fireEvent.click(cloud);
    fireEvent.click(within(form).getByRole('button', { name: 'Lưu kênh' }));
    expect((await screen.findByTestId('channels-note')).textContent).toBe('Đã lưu.');
    expect(setChannels).toHaveBeenCalledWith('p2', ['claude_cloud']);
  });

  it('has no chat input and no ask button (PLAN 4.6)', async () => {
    render(<Connections client={fake()} projects={[P2]} pollMs={POLL} onSessionLost={vi.fn()} />);
    await screen.findByTestId('project-channels');
    expect(screen.getAllByRole('textbox')).toEqual([screen.getByTestId('pair-label')]);
    expect(document.querySelectorAll('textarea, [contenteditable]').length).toBe(0);
    for (const button of screen.getAllByRole('button')) {
      expect(button.textContent).not.toMatch(/chat|ask|hỏi/i);
    }
  });
});
