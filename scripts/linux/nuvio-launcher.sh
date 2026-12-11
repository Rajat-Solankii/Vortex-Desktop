#!/bin/sh
# Launcher used inside the Flatpak bundle
if [ -x /app/opt/Vortex/bin/Vortex ]; then
    exec /app/opt/Vortex/bin/Vortex "$@"
fi
exec /app/opt/Nuvio/bin/Nuvio "$@"
