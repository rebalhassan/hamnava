// Hamnava integration: gives Hamnava what Wayland withholds from apps.
// Moving, raising and hiding only ever touch windows owned by the calling
// process; nothing here reads window contents.
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Mtk from 'gi://Mtk';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

Gio._promisify(Gio.DBusConnection.prototype, 'call');

// What this extension changed, so disable() can put it back.
const HIDDEN = new Set();
// Placed window -> its target and 'shown' handler, so a re-map Mutter centres
// (e.g. while the screen-share dialog is up) snaps back to where Hamnava put it.
const PLACED = new Map();

const NAME = 'com.rebal.hamnava.Shell';
const PATH = '/com/rebal/hamnava/Shell';
const XML = `<node>
  <interface name="${NAME}">
    <property name="Version" type="u" access="read"/>
    <method name="GetPointer"><arg type="d" direction="out"/><arg type="d" direction="out"/><arg type="i" direction="out"/><arg type="i" direction="out"/><arg type="d" direction="out"/><arg type="b" direction="out"/></method>
    <method name="GetPrimaryMonitor"><arg type="i" direction="out"/><arg type="i" direction="out"/><arg type="i" direction="out"/><arg type="i" direction="out"/><arg type="d" direction="out"/></method>
    <method name="ListWindows"><arg type="a(sss)" direction="out"/></method>
    <method name="Foreground"><arg type="s" direction="out"/></method>
    <method name="Focus"><arg type="s" name="id" direction="in"/><arg type="b" direction="out"/></method>
    <method name="Place"><arg type="s" name="title" direction="in"/><arg type="i" name="x" direction="in"/><arg type="i" name="y" direction="in"/><arg type="b" direction="out"/></method>
    <method name="SetHidden"><arg type="b" name="hidden" direction="in"/><arg type="b" direction="out"/></method>
  </interface>
</node>`;

async function callerPid(invocation) {
    const reply = await Gio.DBus.session.call(
        'org.freedesktop.DBus', '/org/freedesktop/DBus', 'org.freedesktop.DBus',
        'GetConnectionUnixProcessID', new GLib.Variant('(s)', [invocation.get_sender()]),
        null, Gio.DBusCallFlags.NONE, -1, null);
    return reply.deepUnpack()[0];
}

function monitorGeometry(index) {
    const rect = global.display.get_monitor_geometry(index);
    return [rect.x, rect.y, rect.width, rect.height, global.display.get_monitor_scale(index)];
}

function otherWindows(pid) {
    return global.display.list_all_windows().filter(w =>
        w.get_window_type() === Meta.WindowType.NORMAL && !w.skip_taskbar && w.get_pid() !== pid);
}

// Runs `body(pid, ...args)` and replies with `signature`, or a D-Bus error.
function reply(signature, body) {
    return (params, invocation) => {
        callerPid(invocation)
            .then(pid => invocation.return_value(new GLib.Variant(signature, body(pid, ...params))))
            .catch(e => invocation.return_dbus_error(`${NAME}.Error`, String(e)));
    };
}

const Impl = {
    get Version() {
        return 1;
    },
    GetPointerAsync: reply('(ddiidb)', () => {
        const [x, y] = global.get_pointer();
        const index = global.display.get_monitor_index_for_rect(
            new Mtk.Rectangle({x, y, width: 1, height: 1}));
        const [mx, my, , , scale] = monitorGeometry(index);
        return [x, y, mx, my, scale, index === global.display.get_primary_monitor()];
    }),
    GetPrimaryMonitorAsync: reply('(iiiid)', () =>
        monitorGeometry(global.display.get_primary_monitor())),
    ListWindowsAsync: reply('(a(sss))', pid => [otherWindows(pid).map(w =>
        [String(w.get_id()), w.get_title() ?? '', w.get_wm_class() ?? ''])]),
    ForegroundAsync: reply('(s)', pid => {
        const w = global.display.focus_window;
        return [w && w.get_pid() !== pid ? String(w.get_id()) : ''];
    }),
    FocusAsync: reply('(b)', (pid, id) => {
        const w = otherWindows(pid).find(win => String(win.get_id()) === id);
        if (w)
            Main.activateWindow(w);
        return [Boolean(w)];
    }),
    PlaceAsync: reply('(b)', (pid, title, x, y) => {
        const w = global.display.list_all_windows().find(win =>
            win.get_pid() === pid && win.get_title() === title);
        if (w) {
            // Keep it below the top bar, which covers even keep-above windows;
            // a full-monitor overlay is left where it was put.
            const index = global.display.get_monitor_index_for_rect(
                new Mtk.Rectangle({x, y, width: 1, height: 1}));
            const area = Main.layoutManager.getWorkAreaForMonitor(index);
            if (w.get_frame_rect().height < area.height)
                y = Math.max(y, area.y);
            w.move_frame(true, x, y);
            w.make_above();
            w.stick();
            const placed = PLACED.get(w);
            if (placed) {
                placed.x = x;
                placed.y = y;
            } else {
                const target = {x, y};
                target.id = w.connect('shown', () => w.move_frame(true, target.x, target.y));
                w.connect('unmanaged', () => PLACED.delete(w));
                PLACED.set(w, target);
            }
        }
        return [Boolean(w)];
    }),
    SetHiddenAsync: reply('(b)', (pid, hidden) => {
        let matched = false;
        for (const actor of global.get_window_actors()) {
            if (actor.meta_window?.get_pid() !== pid)
                continue;
            actor.opacity = hidden ? 0 : 255;
            if (hidden)
                HIDDEN.add(actor);
            else
                HIDDEN.delete(actor);
            matched = true;
        }
        return [matched];
    }),
};

export default class HamnavaExtension extends Extension {
    enable() {
        this._object = Gio.DBusExportedObject.wrapJSObject(XML, Impl);
        this._object.export(Gio.DBus.session, PATH);
        this._owner = Gio.bus_own_name_on_connection(
            Gio.DBus.session, NAME, Gio.BusNameOwnerFlags.NONE, null, null);
    }

    disable() {
        Gio.bus_unown_name(this._owner);
        this._owner = null;
        this._object.unexport();
        this._object = null;
        // Only still-live actors and windows; destroyed ones are gone from these lists.
        for (const actor of global.get_window_actors()) {
            if (HIDDEN.has(actor))
                actor.opacity = 255;
        }
        for (const w of global.display.list_all_windows()) {
            const placed = PLACED.get(w);
            if (placed) {
                w.disconnect(placed.id);
                w.unmake_above();
                w.unstick();
            }
        }
        HIDDEN.clear();
        PLACED.clear();
    }
}
