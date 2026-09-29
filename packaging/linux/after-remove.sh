#!/bin/bash
# .deb post-remove for OpenKB-KVM (macros filled in by electron-builder).

# --- electron-builder's default step (templates/linux/after-remove.tpl) ---
if type update-alternatives >/dev/null 2>&1; then
    update-alternatives --remove '${executable}' '/usr/bin/${executable}'
else
    rm -f '/usr/bin/${executable}'
fi

# --- OpenKB-KVM: withdraw the uinput rule after-install.sh added ---
if [ "$1" = "remove" ] || [ "$1" = "purge" ]; then
    rm -f /etc/udev/rules.d/70-openkb-kvm-uinput.rules
    if hash udevadm 2>/dev/null; then
        udevadm control --reload-rules || true
    fi
fi
