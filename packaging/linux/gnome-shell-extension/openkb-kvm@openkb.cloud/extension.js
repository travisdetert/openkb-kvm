// OpenKB-KVM edge barriers for GNOME Shell (ADR 0052,
// docs/linux-desktop-integration.md).
//
// Replaces the InputCapture portal's part in OpenKB-KVM on GNOME — pointer
// barriers on the screen edges that lead to another machine, and putting the
// pointer back — without a consent dialog at every start. It carries no
// keystrokes: the daemon reads forwarded input from evdev, as it does with the
// portal.
//
// Only the installed daemon may connect. It calls Open(socket) on the session
// bus; the caller's executable is checked, and everything after that flows over
// the private socket it handed over — never over the bus, where any process of
// the user can listen.

import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Clutter from 'gi://Clutter';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const BUS_NAME = 'org.openkb.KVM.Shell';
const OBJECT_PATH = '/org/openkb/KVM/Shell';
const PROTOCOL_VERSION = 1;
const IFACE = `<node>
  <interface name="org.openkb.KVM.Shell1">
    <method name="Open">
      <arg type="h" direction="in" name="socket"/>
      <arg type="u" direction="out" name="version"/>
    </method>
  </interface>
</node>`;

/** Executables allowed to connect: the installed daemon, per install kind. */
function allowedDaemons() {
    return [
        GLib.build_filenamev([GLib.get_home_dir(), '.local/share/openkb-kvm/app/resources/bin/openkb-kvm-daemon']),
        '/opt/OpenKB-KVM/resources/bin/openkb-kvm-daemon',
    ];
}

/** The executable behind a bus connection, or null. */
function callerExecutable(sender) {
    try {
        const reply = Gio.DBus.session.call_sync(
            'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
            'GetConnectionUnixProcessID', new GLib.Variant('(s)', [sender]),
            new GLib.VariantType('(u)'), Gio.DBusCallFlags.NONE, 2000, null);
        const [pid] = reply.deepUnpack();
        return GLib.file_read_link(`/proc/${pid}/exe`);
    } catch (e) {
        return null;
    }
}

/** The outer edges of each monitor that nothing continues past. */
function outerSegments(monitors, edges) {
    const [left, right, top, bottom] = edges;
    const segs = [];
    const overlaps = (a1, a2, b1, b2) => Math.min(a2, b2) > Math.max(a1, b1);
    for (const m of monitors) {
        const r = m.x + m.width, b = m.y + m.height;
        const touches = (test) => monitors.some(o => o !== m && test(o));
        if (left && !touches(o => o.x + o.width === m.x && overlaps(o.y, o.y + o.height, m.y, b)))
            segs.push({x1: m.x, y1: m.y, x2: m.x, y2: b, dir: Meta.BarrierDirection.POSITIVE_X});
        if (right && !touches(o => o.x === r && overlaps(o.y, o.y + o.height, m.y, b)))
            segs.push({x1: r, y1: m.y, x2: r, y2: b, dir: Meta.BarrierDirection.NEGATIVE_X});
        if (top && !touches(o => o.y + o.height === m.y && overlaps(o.x, o.x + o.width, m.x, r)))
            segs.push({x1: m.x, y1: m.y, x2: r, y2: m.y, dir: Meta.BarrierDirection.POSITIVE_Y});
        if (bottom && !touches(o => o.y === b && overlaps(o.x, o.x + o.width, m.x, r)))
            segs.push({x1: m.x, y1: b, x2: r, y2: b, dir: Meta.BarrierDirection.NEGATIVE_Y});
    }
    return segs;
}

class Client {
    constructor(fd, onClose) {
        const socket = Gio.Socket.new_from_fd(fd);
        // GJS exposes g_socket_connection_factory_create_connection() on the
        // socket, not as a SocketConnection static (which is undefined).
        this._conn = socket.connection_factory_create_connection();
        this._in = new Gio.DataInputStream({base_stream: this._conn.get_input_stream()});
        this._out = this._conn.get_output_stream();
        this._onClose = onClose;
        this._barriers = [];
        this._edges = [true, true, true, true];
        this._enabled = true;
        this._hitActive = false;
        this._monitorsId = Main.layoutManager.connect('monitors-changed', () => {
            this._sendZones();
            this._rebuild();
        });
        this._sendZones();
        this._rebuild();
        this._read();
    }

    _send(obj) {
        try {
            const bytes = new TextEncoder().encode(`${JSON.stringify({v: PROTOCOL_VERSION, ...obj})}\n`);
            this._out.write_all(bytes, null);
        } catch (e) {
            this.close();
        }
    }

    _sendZones() {
        const zones = Main.layoutManager.monitors.map(m => [m.x, m.y, m.width, m.height]);
        this._send({t: 'zones', zones});
    }

    _read() {
        this._in.read_line_async(GLib.PRIORITY_DEFAULT, null, (stream, res) => {
            let line;
            try {
                [line] = stream.read_line_finish_utf8(res);
            } catch (e) {
                line = null;
            }
            if (line === null) {
                this.close();
                return;
            }
            try {
                this._handle(JSON.parse(line));
            } catch (e) {
                // Malformed input from the daemon: ignore the line, keep the channel.
            }
            this._read();
        });
    }

    _handle(msg) {
        switch (msg.t) {
        case 'edges':
            if (Array.isArray(msg.edges) && msg.edges.length === 4)
                this._edges = msg.edges.map(Boolean);
            this._rebuild();
            break;
        case 'enabled':
            this._enabled = Boolean(msg.on);
            this._rebuild();
            break;
        case 'release': {
            const x = Number(msg.x), y = Number(msg.y);
            if (Number.isFinite(x) && Number.isFinite(y))
                Clutter.get_default_backend().get_default_seat().warp_pointer(Math.round(x), Math.round(y));
            this._hitActive = false;
            break;
        }
        }
    }

    _clearBarriers() {
        for (const b of this._barriers)
            b.destroy();
        this._barriers = [];
    }

    _rebuild() {
        this._clearBarriers();
        this._hitActive = false;
        if (!this._enabled)
            return;
        for (const s of outerSegments(Main.layoutManager.monitors, this._edges)) {
            const barrier = new Meta.Barrier({
                backend: global.backend, x1: s.x1, y1: s.y1, x2: s.x2, y2: s.y2, directions: s.dir,
            });
            barrier.connect('hit', (_b, event) => {
                // One report per press against the edge, like the portal's
                // Activated; the daemon's push logic decides the crossing.
                if (this._hitActive)
                    return;
                this._hitActive = true;
                this._send({t: 'hit', x: event.x, y: event.y});
            });
            barrier.connect('left', () => {
                this._hitActive = false;
            });
            this._barriers.push(barrier);
        }
    }

    close() {
        if (this._closed)
            return;
        this._closed = true;
        this._clearBarriers();
        Main.layoutManager.disconnect(this._monitorsId);
        try {
            this._conn.close(null);
        } catch (e) {}
        this._onClose(this);
    }
}

export default class OpenKbKvmExtension extends Extension {
    enable() {
        this._client = null;
        this._exported = Gio.DBusExportedObject.wrapJSObject(IFACE, {
            OpenAsync: (params, invocation) => this._open(params, invocation),
        });
        this._exported.export(Gio.DBus.session, OBJECT_PATH);
        this._ownerId = Gio.bus_own_name(Gio.BusType.SESSION, BUS_NAME, Gio.BusNameOwnerFlags.NONE,
            null, null, null);
    }

    _open([index], invocation) {
        const exe = callerExecutable(invocation.get_sender());
        if (!exe || !allowedDaemons().includes(exe)) {
            console.warn(`OpenKB-KVM: refused Open() from ${exe ?? 'an unknown process'}`);
            invocation.return_dbus_error('org.freedesktop.DBus.Error.AccessDenied',
                'only the installed OpenKB-KVM daemon may connect');
            return;
        }
        let fd;
        try {
            fd = invocation.get_message().get_unix_fd_list().get(index);
        } catch (e) {
            invocation.return_dbus_error('org.freedesktop.DBus.Error.InvalidArgs', 'no socket passed');
            return;
        }
        // One client: a daemon restart replaces the old connection.
        this._client?.close();
        this._client = new Client(fd, (c) => {
            if (this._client === c)
                this._client = null;
        });
        console.log(`OpenKB-KVM: daemon connected (${exe})`);
        invocation.return_value(new GLib.Variant('(u)', [PROTOCOL_VERSION]));
    }

    disable() {
        this._client?.close();
        this._client = null;
        this._exported?.unexport();
        this._exported = null;
        if (this._ownerId)
            Gio.bus_unown_name(this._ownerId);
        this._ownerId = null;
    }
}
