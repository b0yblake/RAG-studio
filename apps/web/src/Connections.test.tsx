import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Outcome } from './api.ts';
import { Connections } from './Connections.tsx';
import type {
  AiClient,
  AiClients,
  Binding,
  ChannelsInfo,
  ConnectionsClient,
  IssuedPairing,
  Pairing,
} from './connectionsApi.ts';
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
  purpose: 'read',
  device_label: 'Laptop B',
  expires_at: '2026-12-19T10:05:00Z',
  hub_url: 'https://hub.lab.internal:8443',
};

function pairing(state: Pairing['state'], over: Partial<Pairing> = {}): Pairing {
  return {
    id: 'pr1',
    project_id: 'p1',
    channel: 'internal',
    purpose: 'read',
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
    kind: 'device',
    project_id: 'p1',
    project_name: 'Thanh toán',
    channel: 'internal',
    purpose: 'read',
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

const OFF: AiClients = { enabled: false, mcp_url: null, identity_linked: false, clients: [] };
const CHATGPT: AiClient = {
  id: 'c-1',
  label: 'ChatGPT',
  channel: 'chatgpt',
  channel_open: true,
  permission: null,
};

/** A Hub with MCP over HTTPS on and ChatGPT registered. */
function on(client: Partial<AiClient> = {}, over: Partial<AiClients> = {}): AiClients {
  return {
    enabled: true,
    mcp_url: 'https://hub.lab.internal:8443/mcp/projects/p1',
    identity_linked: true,
    clients: [{ ...CHATGPT, ...client }],
    ...over,
  };
}

const chatgptBinding = (over: Partial<Binding> = {}) =>
  binding({ id: 'c1', kind: 'client', channel: 'chatgpt', device_label: 'ChatGPT', device_name: null, ...over });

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
    aiClients: () => Promise.resolve(ok(OFF)),
    allowClient: () => Promise.resolve(network()),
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
    expect(issue).toHaveBeenCalledWith('p1', 'read', 'internal', 'Laptop B');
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
      expect(issue).toHaveBeenCalledWith('p1', 'read', 'claude_cloud', 'Cloud B');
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

  it('says when the Hub does not serve AI over HTTPS and offers nothing to allow', async () => {
    render(<Connections client={fake()} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    expect((await screen.findByTestId('ai-clients-off')).textContent).toContain('chưa bật');
    expect(screen.queryByRole('button', { name: /Cho phép/ })).toBeNull();
  });

  it('allows ChatGPT without calling it connected, then revokes it with the devices', async () => {
    let given: Binding | null = null;
    const allowClient = vi.fn(() => {
      given = chatgptBinding();
      return Promise.resolve(ok(given));
    });
    const revoke = vi.fn(() => {
      given = null;
      return Promise.resolve(ok(chatgptBinding({ status: 'revoked' })));
    });
    const client = fake({
      aiClients: () => Promise.resolve(ok(on({ permission: given }))),
      bindings: () => Promise.resolve(ok(given === null ? [] : [given])),
      allowClient,
      revoke,
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    const state = () => screen.getByTestId('ai-client-state').textContent;
    fireEvent.click(await screen.findByRole('button', { name: 'Cho phép ChatGPT' }));
    await screen.findByRole('button', { name: 'Gia hạn ChatGPT' });
    expect(allowClient).toHaveBeenCalledWith('p1', 'c-1');
    expect(screen.getByTestId('mcp-url').textContent).toBe('https://hub.lab.internal:8443/mcp/projects/p1');
    expect(state()).toBe('Đã cho phép, Hub chưa nhận yêu cầu nào từ ChatGPT');
    expect(screen.getByTestId('ai-clients').textContent).toContain('chưa có nghĩa là AI đã kết nối được');
    const row = screen.getByTestId('device-row').textContent;
    expect(row).toContain('đăng nhập qua HTTPS');
    expect(row).toContain('Đã cho phép');
    expect(document.body.textContent).not.toMatch(/Đang dùng|Đã kết nối/);

    fireEvent.click(screen.getByRole('button', { name: 'Thu hồi' }));
    await screen.findByRole('button', { name: 'Cho phép ChatGPT' });
    expect(revoke).toHaveBeenCalledWith('c1');
    expect(state()).toBe('Chưa cho phép');
  });

  it('tells apart a client the Hub has heard from and one whose time is over', async () => {
    const states: [Partial<Binding>, string][] = [
      [{ last_used_at: '2026-12-20T03:00:00Z' }, 'yêu cầu gần nhất'],
      [{ status: 'expired' }, 'Quyền đã hết hạn'],
    ];
    for (const [over, text] of states) {
      const client = fake({ aiClients: () => Promise.resolve(ok(on({ permission: chatgptBinding(over) }))) });
      const page = render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
      expect((await screen.findByTestId('ai-client-state')).textContent).toContain(text);
      page.unmount();
    }
  });

  it('cannot allow a client without a linked account or an open channel, and explains a refusal', async () => {
    const button = () => screen.findByRole<HTMLButtonElement>('button', { name: 'Cho phép ChatGPT' });
    for (const [info, note] of [
      [on({}, { identity_linked: false }), 'identity-missing'],
      [on({ channel_open: false }), null],
    ] as const) {
      const client = fake({ aiClients: () => Promise.resolve(ok(info)) });
      const page = render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
      expect((await button()).disabled).toBe(true);
      expect(screen.queryByTestId('identity-missing') === null).toBe(note === null);
      page.unmount();
    }
    const client = fake({
      aiClients: () => Promise.resolve(ok(on())),
      allowClient: () => Promise.resolve(err<Binding>(403, 'channel_not_enabled')),
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    fireEvent.click(await button());
    expect((await screen.findByTestId('ai-clients-error')).textContent).toContain('chưa mở kênh');
  });

  it('has no chat input and no ask button (PLAN 4.6)', async () => {
    const client = fake({ aiClients: () => Promise.resolve(ok(on())) });
    render(<Connections client={client} projects={[P2]} pollMs={POLL} onSessionLost={vi.fn()} />);
    await screen.findByTestId('project-channels');
    await screen.findByTestId('ai-client');
    expect(screen.getAllByRole('textbox')).toEqual([screen.getByTestId('pair-label')]);
    expect(document.querySelectorAll('textarea, [contenteditable]').length).toBe(0);
    for (const button of screen.getAllByRole('button')) {
      // The name of a product is not a chat box.
      expect(button.textContent.replaceAll('ChatGPT', '')).not.toMatch(/chat|ask|hỏi/i);
    }
  });

  it('lets an editor pair a folder that sends drafts, apart from reading', async () => {
    const issue = vi.fn(() => Promise.resolve(ok<IssuedPairing>({ ...ISSUED, purpose: 'sync' })));
    const client = fake({
      issue,
      channels: () => Promise.resolve(ok<ChannelsInfo>({ channels: ['claude_cloud'], available: ['claude_cloud'] })),
      pairing: () => Promise.resolve(ok(pairing('issued', { purpose: 'sync' }))),
      bindings: () =>
        Promise.resolve(ok([binding({ id: 'b1' }), binding({ id: 'b2', purpose: 'sync', device_label: 'Thư mục A' })])),
    });
    render(<Connections client={client} projects={[P1]} pollMs={POLL} onSessionLost={vi.fn()} />);
    expect((await screen.findAllByTestId('device-purpose')).map((cell) => cell.textContent)).toEqual([
      'Cho AI đọc',
      'Gửi nháp từ thư mục',
    ]);
    // Reading stays the default; a folder is never offered an AI channel.
    expect(screen.getByTestId<HTMLSelectElement>('pair-purpose').value).toBe('read');
    fireEvent.change(screen.getByTestId('pair-purpose'), { target: { value: 'sync' } });
    expect(screen.queryByTestId('pair-channel')).toBeNull();
    expect(screen.getByTestId('pair-sync-note').textContent).toContain('không công bố');
    typeLabel('Laptop B');
    fireEvent.click(screen.getByRole('button', { name: 'Tạo mã ghép' }));
    const command = await screen.findByTestId('pairing-command');
    expect(issue).toHaveBeenCalledWith('p1', 'sync', 'internal', 'Laptop B');
    expect(command.textContent).toBe('--hub https://hub.lab.internal:8443 --project p1 --device-name "Laptop B"');
    expect(command.textContent).not.toContain(ISSUED.code);
  });

  it('offers a reader only what reads', async () => {
    const reader: ProjectSummary = { ...P1, role: 'reader' };
    render(<Connections client={fake()} projects={[reader]} pollMs={POLL} onSessionLost={vi.fn()} />);
    expect(await screen.findByTestId('pair-channel')).toBeTruthy();
    expect(screen.queryByTestId('pair-purpose')).toBeNull();
  });
});
