import { type HubStatus, readinessText } from './hub.ts';

/** The state of one Hub: being checked, unreachable, or what it reports. */
export function HubDetails({ state }: { state: { kind: 'loading' } | HubStatus }) {
  if (state.kind === 'loading') return <p role="status">Đang kiểm tra Hub…</p>;
  if (state.kind === 'offline') {
    return (
      <p role="alert" className="offline">
        Không kết nối được Hub. Không hiển thị dữ liệu khi mất kết nối.
      </p>
    );
  }
  return (
    <dl>
      <dt>Sản phẩm</dt>
      <dd>{state.build.product}</dd>
      <dt>Phiên bản</dt>
      <dd data-testid="hub-version">{state.build.version}</dd>
      <dt>API</dt>
      <dd>{state.build.api_version}</dd>
      <dt>Bản build</dt>
      <dd>{state.build.build_profile}</dd>
      <dt>Trạng thái</dt>
      <dd data-testid="hub-readiness" className={state.readiness.status === 'ready' ? 'ready' : 'not-ready'}>
        {readinessText(state.readiness)}
      </dd>
    </dl>
  );
}
