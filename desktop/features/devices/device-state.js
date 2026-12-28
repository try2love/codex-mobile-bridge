'use strict';
// The gateway lists the most recent login first. Keep the individual rows for
// usage, IP rules and login activity. Older gateways don't assert any grouping.
function groupDeviceSessions(sessions) {
  const groups = new Map();
  for (const session of sessions) {
    const id = (session.trustedDevice && session.deviceId) || session.id;
    let device = groups.get(id);
    if (!device) {
      device = {...session, logins: []};
      groups.set(id, device);
    }
    if (device.name === undefined && session.name !== undefined) device.name = session.name;
    device.logins.push(session);
  }
  return [...groups.values()];
}

function DesktopDeviceState({request, redraw, feedback, setWriting}) {
  let data = null,
    draft = null,
    pending,
    usageRequest,
    error = '';
  const state = () => ({
    data,
    devices: data ? groupDeviceSessions(data.sessions) : [],
    policy: draft ?? data?.policy,
    dirty: !!draft,
    busy: !!pending,
    writing: !!pending?.writing,
    error,
  });
  const load = () => change({action: 'list'});
  const cancelUsage = () => {
    usageRequest = null;
  };
  function reset() {
    if (pending?.writing) setWriting(false);
    data = draft = pending = usageRequest = null;
    error = '';
  }
  function editPolicy(policy) {
    if (pending || !data) return;
    draft = policy;
    redraw();
  }
  function impact({id, ip}, list = data) {
    if (ip) {
      const {policy, autoBlocks} = list;
      const manual = policy.blocklist.includes(ip),
        restricted = policy.allowlistEnabled && !policy.allowlist.includes(ip);
      const entry = autoBlocks?.find((row) => row.ip === ip);
      return {manual, restricted, signature: JSON.stringify([entry, manual, restricted])};
    }
    const selected = list.sessions.find((row) => row.id === id);
    const sessions = list.sessions.filter((row) => row.ip === selected?.ip);
    const ids = sessions.map((row) => row.id).sort();
    return {sessions, signature: JSON.stringify([selected?.ip, selected?.source, ids])};
  }
  const without = (list, id) => ({...list, sessions: list.sessions.filter((row) => row.id !== id)});
  function expire(id) {
    if (!data?.sessions.some((row) => row.id === id)) return;
    data = without(data, id);
    feedback('登录设备已失效', true);
    if (!pending) return void load();
    pending.expired = id; // A concurrent list read may still include this login.
    redraw();
  }
  async function usage(id) {
    const read = (usageRequest = Symbol());
    try {
      const result = await request({action: 'usage', id});
      if (read === usageRequest) return result;
    } catch (cause) {
      if (read !== usageRequest) return;
      if (cause.message.includes('登录设备已失效')) expire(id);
      else throw cause;
    }
  }
  async function change(payload, confirmed, report = feedback) {
    const {action, id} = payload,
      writing = action !== 'list';
    if (pending || (action === 'save' && !draft)) return false;
    if (writing && draft && action !== 'save') {
      report('请先保存 IP 规则。', true);
      return false;
    }
    const token = (pending = {writing});
    error = '';
    if (writing) setWriting(true);
    redraw();
    try {
      if (action === 'block' || action === 'unblock') {
        const expected = confirmed ?? impact(payload);
        const fresh = await request({action: 'list'});
        if (pending !== token) return false;
        if (expected.signature !== impact(payload, fresh).signature) {
          data = fresh;
          feedback('设备或封禁记录已变化，请重新确认。', true);
          return false;
        }
      }
      const result = await request(action === 'save' ? {action, policy: draft} : payload);
      if (pending !== token) return false;
      data = token.expired ? without(result, token.expired) : result;
      if (writing) draft = null;
      return true;
    } catch (cause) {
      if (pending !== token) return false;
      if (!writing) error = cause.message || '设备列表读取失败';
      else if (action === 'rename' && cause.message.includes('登录设备已失效')) token.reload = true;
      else {
        if (action === 'revoke-device') token.refresh = true;
        report(cause.message, true);
      }
      return false;
    } finally {
      if (pending === token) {
        pending = null;
        if (writing) setWriting(false);
        if (token.reload) expire(id);
        else if (token.refresh) void load();
        else redraw();
      }
    }
  }
  return {state, reset, load, change, editPolicy, usage, cancelUsage, impact};
}
