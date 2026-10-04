# shellcheck shell=bash
# Find the processes this project started — and nothing else.
#
# Sourced by dev.sh and restart.sh. Requires PROJECT_ROOT to be set.
#
# Why this exists: the stop scripts used to select victims with `pgrep -f`
# patterns ("openkb", "electron.*openkb", "node.*dev"). A pattern matches the
# whole command line, and on these machines unrelated processes carry "openkb"
# in theirs — sibling Electron apps under ~/Sites/openkb-*, and mysqld, whose
# `--log-error=<host>.openkb.cloud.err` names the machine. A "clean restart" of
# the KVM SIGKILLed mysqld. A stop script must never *search* by name.
#
# A process is ours only if its program is one of ours:
#   - its executable is named exactly `openkb-kvm-daemon`, or
#   - its executable, or the script node is running, lives under this project's
#     node_modules — the repository root's or ui/'s (Electron, electron-vite,
#     vite). Vite and Electron actually resolve from the ROOT one; matching only
#     ui/node_modules missed them, so every restart left the old UI running —
#     a Linux laptop reached five app instances, each stopping and restarting the
#     daemon under the others.
# Match is on the program path, never on arguments, so an editor or shell that
# merely mentions a project path is not selected. The calling shell and its
# ancestors are always excluded.

_ours_ancestors() {
    local pid=$$
    while [[ -n "$pid" && "$pid" != "0" && "$pid" != "1" ]]; do
        echo "$pid"
        pid=$(ps -o ppid= -p "$pid" 2>/dev/null | tr -d ' ')
    done
}

# Print one PID per line for every process this project owns.
our_pids() {
    local root_mods="$PROJECT_ROOT/node_modules/" ui_mods="$PROJECT_ROOT/ui/node_modules/"
    local excluded pid args exe rest arg1
    excluded=" $(_ours_ancestors | tr '\n' ' ') "
    while read -r pid args; do
        [[ -z "$pid" || "$excluded" == *" $pid "* ]] && continue
        exe=${args%% *}
        rest=${args#"$exe"}
        rest=${rest# }
        arg1=${rest%% *}
        if [[ "${exe##*/}" == "openkb-kvm-daemon" ]] \
            || [[ "$exe" == "$root_mods"* || "$exe" == "$ui_mods"* ]] \
            || [[ "${exe##*/}" == "node" && ( "$arg1" == "$root_mods"* || "$arg1" == "$ui_mods"* ) ]]; then
            echo "$pid"
        fi
    done < <(ps -axo pid=,args= 2>/dev/null)
}

# Show what our_pids selected, so a stop is never a silent guess.
describe_pids() {
    local pid
    for pid in "$@"; do
        ps -o pid=,args= -p "$pid" 2>/dev/null | cut -c1-140
    done
}

# Stop our processes: SIGTERM, wait up to $1 seconds (default 5), then SIGKILL
# whatever of *ours* remains. Nothing outside our_pids is ever signalled.
stop_ours() {
    local wait_secs="${1:-5}" pids
    pids=$(our_pids)
    if [[ -z "$pids" ]]; then
        echo "✅ No OpenKB-KVM processes running"
        return 0
    fi
    echo "🛑 Stopping OpenKB-KVM processes:"
    # shellcheck disable=SC2086
    describe_pids $pids
    # shellcheck disable=SC2086
    kill -TERM $pids 2>/dev/null || true
    local i
    for ((i = 0; i < wait_secs; i++)); do
        [[ -z "$(our_pids)" ]] && { echo "✅ Stopped"; return 0; }
        sleep 1
    done
    pids=$(our_pids)
    if [[ -n "$pids" ]]; then
        echo "💥 Still running after ${wait_secs}s, forcing:"
        # shellcheck disable=SC2086
        describe_pids $pids
        # shellcheck disable=SC2086
        kill -KILL $pids 2>/dev/null || true
    fi
}
