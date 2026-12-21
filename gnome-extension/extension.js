import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import St from 'gi://St';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const DBUS_IFACE_XML = `
<node>
  <interface name="org.vaansen.Bridge">
    <method name="GetFocusedWindow">
      <arg type="s" direction="out" name="wm_class"/>
      <arg type="s" direction="out" name="title"/>
      <arg type="b" direction="out" name="is_locked"/>
      <arg type="b" direction="out" name="is_fullscreen"/>
    </method>
    <method name="UpdateOverlay">
      <arg type="s" direction="in" name="payload_json"/>
    </method>
    <signal name="FocusedWindowChanged">
      <arg type="s" name="wm_class"/>
      <arg type="s" name="title"/>
      <arg type="b" name="is_locked"/>
      <arg type="b" name="is_fullscreen"/>
    </signal>
    <signal name="ApprovalDecision">
      <arg type="t" name="id"/>
      <arg type="s" name="decision"/>
    </signal>
  </interface>
</node>
`;

export default class VaansenBridgeExtension extends Extension {
    enable() {
        this._pill = new St.Label({
            style_class: 'vaansen-pill vaansen-idle',
            text: 'Vaansen · Guide',
            reactive: false,
            can_focus: false,
            track_hover: false,
            visible: false,
        });
        this._caption = new St.Label({
            style_class: 'vaansen-caption',
            text: '',
            reactive: false,
            can_focus: false,
            visible: false,
        });
        this._spotlight = new St.Widget({
            style_class: 'vaansen-spotlight',
            reactive: false,
            can_focus: false,
            visible: false,
        });
        this._reticle = new St.Widget({
            style_class: 'vaansen-reticle',
            reactive: false,
            can_focus: false,
            visible: false,
        });
        this._callout = new St.Label({
            style_class: 'vaansen-callout',
            text: '',
            reactive: false,
            can_focus: false,
            visible: false,
        });
        this._approvalBox = new St.BoxLayout({
            style_class: 'vaansen-approval-card',
            vertical: true,
            reactive: true,
            visible: false,
        });
        this._approvalText = new St.Label({
            style_class: 'vaansen-approval-text',
            text: '',
        });
        this._approvalButtons = new St.BoxLayout({
            style_class: 'vaansen-approval-actions',
            vertical: false,
        });
        this._approveBtn = new St.Button({
            style_class: 'vaansen-btn-approve',
            label: 'Approve Once',
        });
        this._cancelBtn = new St.Button({
            style_class: 'vaansen-btn-cancel',
            label: 'Cancel',
        });
        this._approvalButtons.add_child(this._cancelBtn);
        this._approvalButtons.add_child(this._approveBtn);
        this._approvalBox.add_child(this._approvalText);
        this._approvalBox.add_child(this._approvalButtons);

        this._activeApprovalId = 0;
        this._hideTimeoutId = 0;
        this._approveBtn.connect('clicked', () => this._emitApproval('approved'));
        this._cancelBtn.connect('clicked', () => this._emitApproval('cancelled'));

        Main.layoutManager.addTopChrome(this._pill);
        Main.layoutManager.addTopChrome(this._caption);
        Main.layoutManager.addTopChrome(this._spotlight);
        Main.layoutManager.addTopChrome(this._reticle);
        Main.layoutManager.addTopChrome(this._callout);
        Main.layoutManager.addTopChrome(this._approvalBox);
        GLib.idle_add(GLib.PRIORITY_DEFAULT_IDLE, () => {
            this._repositionPill();
            return GLib.SOURCE_REMOVE;
        });

        this._dbus = Gio.DBusExportedObject.wrapJSObject(DBUS_IFACE_XML, this);
        this._dbus.export(Gio.DBus.session, '/org/vaansen/Bridge');
        this._ownerId = Gio.bus_own_name_on_connection(
            Gio.DBus.session,
            'org.vaansen.Bridge',
            Gio.BusNameOwnerFlags.REPLACE,
            null,
            null
        );

        this._focusId = global.display.connect('notify::focus-window', () => {
            this._emitChanged();
        });
        this._shieldId = Main.screenShield
            ? Main.screenShield.connect('active-changed', () => {
                  this._emitChanged();
              })
            : 0;
    }

    disable() {
        if (this._hideTimeoutId) {
            GLib.source_remove(this._hideTimeoutId);
            this._hideTimeoutId = 0;
        }
        if (this._focusId) {
            global.display.disconnect(this._focusId);
            this._focusId = 0;
        }
        if (this._shieldId && Main.screenShield) {
            Main.screenShield.disconnect(this._shieldId);
            this._shieldId = 0;
        }
        if (this._ownerId) {
            Gio.bus_unown_name(this._ownerId);
            this._ownerId = 0;
        }
        if (this._dbus) {
            this._dbus.unexport();
            this._dbus = null;
        }
        for (const actor of [
            this._pill,
            this._caption,
            this._spotlight,
            this._reticle,
            this._callout,
            this._approvalBox,
        ]) {
            if (actor) {
                Main.layoutManager.removeChrome(actor);
                actor.destroy();
            }
        }
        this._pill = null;
        this._caption = null;
        this._spotlight = null;
        this._reticle = null;
        this._callout = null;
        this._approvalBox = null;
    }

    _repositionPill() {
        const monitor = Main.layoutManager.primaryMonitor;
        if (!monitor || !this._pill) {
            return;
        }
        const x = monitor.x + Math.floor((monitor.width - this._pill.width) / 2);
        const y = monitor.y + 42;
        this._pill.set_position(x, y);

        if (this._caption && this._caption.visible) {
            const cx = monitor.x + Math.floor((monitor.width - this._caption.width) / 2);
            this._caption.set_position(cx, y + this._pill.height + 6);
        }
        if (this._approvalBox && this._approvalBox.visible) {
            const ax = monitor.x + Math.floor((monitor.width - this._approvalBox.width) / 2);
            this._approvalBox.set_position(ax, y + this._pill.height + 40);
        }
    }

    _snapshot() {
        const isLocked = Boolean(Main.screenShield && Main.screenShield.locked);
        if (isLocked) {
            return ['', '', true, false];
        }
        const win = global.display.focus_window;
        if (!win) {
            return ['', '', false, false];
        }
        const wmClass = win.get_wm_class() || '';
        const title = win.get_title() || '';
        const isFullscreen = Boolean(win.is_fullscreen());
        return [wmClass, title, false, isFullscreen];
    }

    GetFocusedWindow() {
        return this._snapshot();
    }

    UpdateOverlay(payloadJson) {
        try {
            const msg = JSON.parse(payloadJson);
            if (msg.cmd === 'set_companion_state' && this._pill) {
                const state = msg.state || 'idle';
                const mode = msg.mode || 'guide';
                const line = msg.caption_agent || msg.caption_user || '';
                const isActive = state !== 'idle' || line.length > 0;

                if (this._hideTimeoutId) {
                    GLib.source_remove(this._hideTimeoutId);
                    this._hideTimeoutId = 0;
                }

                this._pill.style_class = `vaansen-pill vaansen-${state}`;
                this._pill.text = `Vaansen · ${state} (${mode})`;
                if (this._caption) {
                    this._caption.text = line;
                    this._caption.visible = line.length > 0;
                }

                if (isActive) {
                    this._pill.visible = true;
                    this._repositionPill();
                } else if (this._pill.visible) {
                    // Hold badge visible for 7 seconds before hiding when idle.
                    this._hideTimeoutId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 7000, () => {
                        this._hideTimeoutId = 0;
                        if (this._pill) {
                            this._pill.visible = false;
                        }
                        if (this._caption) {
                            this._caption.visible = false;
                        }
                        return GLib.SOURCE_REMOVE;
                    });
                }
            } else if (msg.cmd === 'show_annotation') {
                const ann = msg.annotation || {};
                if (ann.kind === 'spotlight_ring' && ann.target && this._spotlight) {
                    this._spotlight.set_position(ann.target.x, ann.target.y);
                    this._spotlight.set_size(ann.target.width, ann.target.height);
                    this._spotlight.visible = true;
                } else if (ann.kind === 'flying_reticle' && ann.from && ann.to && this._reticle) {
                    this._reticle.set_position(ann.from.x - 10, ann.from.y - 10);
                    this._reticle.visible = true;
                    this._reticle.ease({
                        x: ann.to.x - 10,
                        y: ann.to.y - 10,
                        duration: ann.duration_ms || 150,
                        mode: Clutter.AnimationMode.EASE_OUT_CUBIC,
                    });
                } else if (ann.kind === 'step_callout' && ann.target && this._callout) {
                    this._callout.text = `${ann.step}. ${ann.text || ''}`;
                    this._callout.set_position(ann.target.x, ann.target.y);
                    this._callout.visible = true;
                }
            } else if (msg.cmd === 'clear_annotations') {
                if (this._spotlight) this._spotlight.visible = false;
                if (this._reticle) this._reticle.visible = false;
                if (this._callout) this._callout.visible = false;
            } else if (msg.cmd === 'show_approval_card' && this._approvalBox) {
                this._activeApprovalId = Number(msg.id || 0);
                this._approvalText.text = `${msg.verb || 'Action'} (${msg.target_app || 'app'}): ${msg.detail || ''}\nReason: ${msg.reason || ''}`;
                this._approvalBox.visible = true;
                this._repositionPill();
            } else if (msg.cmd === 'hide_approval_card' && this._approvalBox) {
                this._approvalBox.visible = false;
            }
        } catch (_err) {
            // Ignore malformed overlay JSON payloads.
        }
    }

    _emitApproval(decision) {
        if (this._approvalBox) {
            this._approvalBox.visible = false;
        }
        if (!this._dbus) {
            return;
        }
        this._dbus.emit_signal(
            'ApprovalDecision',
            new GLib.Variant('(ts)', [this._activeApprovalId, decision])
        );
    }

    _emitChanged() {
        if (!this._dbus) {
            return;
        }
        const [wmClass, title, isLocked, isFullscreen] = this._snapshot();
        this._dbus.emit_signal(
            'FocusedWindowChanged',
            new GLib.Variant('(ssbb)', [wmClass, title, isLocked, isFullscreen])
        );
    }
}
