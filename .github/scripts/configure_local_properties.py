"""Write a clean local.properties for desktop CI from base64 and/or individual secrets."""

import base64
import os
import re
from pathlib import Path

STRIPPED_KEY_RE = re.compile(
    r"^(sdk\.dir|NUVIO_RELEASE_(STORE_FILE|STORE_PASSWORD|KEY_ALIAS|KEY_PASSWORD)"
    r"|VORTEX_RELEASE_(STORE_FILE|STORE_PASSWORD|KEY_ALIAS|KEY_PASSWORD)"
    r"|NUVIO_MACOS_(SIGNING_IDENTITY|NOTARY_APPLE_ID|NOTARY_TEAM_ID|NOTARY_PASSWORD|NOTARY_KEYCHAIN_PROFILE|NOTARY_KEYCHAIN_PATH))$"
)

OVERRIDE_KEYS = (
    "NUVIO_SUPABASE_URL",
    "NUVIO_SUPABASE_ANON_KEY",
    "NUVIO_SUPABASE_FALLBACK_URL",
    "TMDB_API_KEY",
    "TRAKT_CLIENT_ID",
    "TRAKT_CLIENT_SECRET",
    "TRAKT_REDIRECT_URI",
    "SIMKL_CLIENT_ID",
    "SIMKL_REDIRECT_URI",
    "SIMKL_APP_NAME",
    "MDBLIST_CLIENT_ID",
    "SENTRY_DSN",
    "SENTRY_DESKTOP_DSN",
    "INTRODB_API_URL",
    "OMDB_API_KEY",
)


def build_properties(
    raw_base64: str = "",
    env: dict[str, str] | None = None,
) -> dict[str, str]:
    props: dict[str, str] = {}
    cleaned_b64 = "".join(raw_base64.split())
    if cleaned_b64:
        decoded = base64.b64decode(cleaned_b64).decode("utf-8")
        for raw_line in decoded.splitlines():
            stripped = raw_line.strip()
            if not stripped or stripped.startswith("#") or "=" not in stripped:
                continue
            key, value = (part.strip() for part in stripped.split("=", 1))
            if not key or STRIPPED_KEY_RE.match(key):
                continue
            props[key] = value

    source_env = os.environ if env is None else env
    for key in OVERRIDE_KEYS:
        value = source_env.get(key, "").strip()
        if value:
            props[key] = value

    return props


def main(target: Path = Path("local.properties")) -> None:
    props = build_properties(os.environ.get("LOCAL_PROPERTIES_BASE64", ""))
    lines = [f"{key}={props[key]}\n" for key in sorted(props)]
    target.write_text("".join(lines), encoding="utf-8", newline="\n")
    print(f"Configured {target} with {len(props)} optional runtime properties.")


if __name__ == "__main__":
    main()
