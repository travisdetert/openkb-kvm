#!/bin/bash
# .deb post-install for OpenKB-KVM. electron-builder fills in the ${...} macros;
# keep shell variables in $plain form here, since any other brace expression
# is read as a macro.

# --- electron-builder's default steps (templates/linux/after-install.tpl) ---
if type update-alternatives 2>/dev/null >&1; then
    if [ -L '/usr/bin/${executable}' -a -e '/usr/bin/${executable}' -a "`readlink '/usr/bin/${executable}'`" != '/etc/alternatives/${executable}' ]; then
        rm -f '/usr/bin/${executable}'
    fi
    update-alternatives --install '/usr/bin/${executable}' '${executable}' '/opt/${sanitizedProductName}/${executable}' 100 || ln -sf '/opt/${sanitizedProductName}/${executable}' '/usr/bin/${executable}'
else
    ln -sf '/opt/${sanitizedProductName}/${executable}' '/usr/bin/${executable}'
fi

if ! { [[ -L /proc/self/ns/user ]] && unshare --user true; }; then
    chmod 4755 '/opt/${sanitizedProductName}/chrome-sandbox' || true
else
    chmod 0755 '/opt/${sanitizedProductName}/chrome-sandbox' || true
fi

if hash update-mime-database 2>/dev/null; then
    update-mime-database /usr/share/mime || true
fi
if hash update-desktop-database 2>/dev/null; then
    update-desktop-database /usr/share/applications || true
fi

# --- OpenKB-KVM: input injection access for the logged-in user (ADR 0014) ---
RULE_SRC='/opt/${sanitizedProductName}/resources/70-openkb-kvm-uinput.rules'
RULE_DST=/etc/udev/rules.d/70-openkb-kvm-uinput.rules
if [ -f "$RULE_SRC" ]; then
    install -m 0644 "$RULE_SRC" "$RULE_DST"
    modprobe uinput 2>/dev/null || true
    if hash udevadm 2>/dev/null; then
        udevadm control --reload-rules || true
        udevadm trigger --subsystem-match=misc --sysname-match=uinput || true
    fi
fi
