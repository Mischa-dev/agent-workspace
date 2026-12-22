"""Run by Hermes's own Python, one question at a time: reads and changes one
profile (``HERMES_HOME``) through Hermes's own functions, so what is saved here
is what Hermes itself would have saved.

The question is JSON on standard input, and the answer the last line of
standard output, after ``ANSWER``: Hermes's modules may print on their own.
"""

import hashlib
import json
import os
import re
import sys
from pathlib import Path

ANSWER = "agent-workspace-answer:"
#: What one answer may hold: the workspace takes 64 KB with its envelope.
ROOM = 52_000
REDACTED = re.compile(r"\[redacted[^\]]*\]", re.IGNORECASE)
MCP_NAME = "agent_workspace"
PLUGIN = "agent-workspace-platform"


class Refused(Exception):
    """Why something wasn't done, for the person who asked."""


def home():
    from hermes_constants import get_hermes_home

    return Path(get_hermes_home())


def digest(text):
    return hashlib.sha256(text.encode()).hexdigest()[:16]


def read(path):
    try:
        return path.read_text(encoding="utf-8")
    except OSError:
        return ""


def replace(path, text):
    """Whole, and through a link to the file it points at."""
    import tempfile

    path = Path(os.path.realpath(path))
    path.parent.mkdir(parents=True, exist_ok=True)
    mode = path.stat().st_mode & 0o777 if path.exists() else 0o600
    handle, temporary = tempfile.mkstemp(dir=str(path.parent), prefix="." + path.name)
    try:
        with os.fdopen(handle, "w", encoding="utf-8") as file:
            file.write(text)
        os.chmod(temporary, mode)
        os.replace(temporary, path)
    except BaseException:
        try:
            os.unlink(temporary)
        except OSError:
            pass
        raise


def managed_by():
    """Who looks after this install's files, when Hermes itself won't write
    them (a Nix or Homebrew install)."""
    try:
        from hermes_cli.config import get_managed_system

        return get_managed_system()
    except ImportError:
        return None


def need_unmanaged():
    system = managed_by()
    if system:
        raise Refused(f"{system} manages this Hermes, so its settings are changed in its own configuration.")


def same_text(asked, current, what):
    """Two people editing at once: the second is told, not overwritten."""
    if asked.get("hash") and asked["hash"] != digest(current):
        raise Refused(f"{what} changed since you opened it. Open it again to see the latest.")


def no_marks(text, current):
    """The workspace blanks what looks like a secret on the way here. Saving
    that would write the blank over the real one."""
    if len(REDACTED.findall(text)) > len(REDACTED.findall(current)):
        raise Refused("That text holds something that looks like a password or key, so it wasn't saved. Edit it on the computer.")


# --------------------------------------------------------------------- model


def model(asked):
    from hermes_cli.inventory import build_models_payload, load_picker_context

    context = load_picker_context()
    answer = {"model": context.current_model, "provider": context.current_provider}
    if not asked.get("choices"):
        return answer
    payload = build_models_payload(
        context, explicit_only=True, probe_custom_providers=False, probe_current_custom_provider=True, max_models=80
    )
    left = ROOM
    providers = []
    for row in payload.get("providers") or []:
        models = []
        for name in row.get("models") or []:
            left -= len(str(name)) + 4
            if left < 0:
                break
            models.append(str(name))
        providers.append({"id": str(row.get("slug")), "name": str(row.get("name") or row.get("slug")), "models": models})
    answer["providers"] = providers
    return answer


def set_model(asked):
    need_unmanaged()
    from hermes_cli.config import load_config, save_config

    provider, name = str(asked.get("provider") or "").strip(), str(asked.get("model") or "").strip()
    if not provider or not name:
        raise Refused("Pick a model.")
    config = load_config()
    entry = (config.get("providers") or {}).get(provider) if isinstance(config.get("providers"), dict) else None
    base = str(entry.get("base_url") or "") if isinstance(entry, dict) else ""
    try:
        from hermes_cli.web_server import _apply_main_model_assignment, _normalize_main_model_assignment

        provider, name = _normalize_main_model_assignment(provider, name)
        config["model"] = _apply_main_model_assignment(config.get("model", {}), provider, name, base)
    except ImportError:
        # Hermes without its web parts: the same change, by hand.
        current = config.get("model")
        current = dict(current) if isinstance(current, dict) else {}
        if str(current.get("provider") or "").lower() != provider.lower():
            current.pop("base_url", None)
            current.pop("api_key", None)
        current.pop("context_length", None)
        current.update({"provider": provider, "default": name})
        if base:
            current["base_url"] = base
        config["model"] = current
    save_config(config)
    return model({})


# --------------------------------------------------------- personality, memory


def personality(_asked):
    text = read(home() / "SOUL.md")
    if len(text.encode()) > ROOM:
        return {"tooLong": True}
    return {"text": text, "hash": digest(text)}


def set_personality(asked):
    path = home() / "SOUL.md"
    current = read(path)
    text = str(asked.get("text") or "").strip() + "\n"
    same_text(asked, current, "Its personality")
    no_marks(text, current)
    if not os.access(os.path.realpath(path) if path.exists() else path.parent, os.W_OK):
        raise Refused("That file can't be changed by the account Hermes runs as.")
    replace(path, text)
    return personality({})


MEMORIES = {"notes": ("MEMORY.md", "memory_char_limit", 2200), "people": ("USER.md", "user_char_limit", 1375)}


def memory(_asked):
    from hermes_cli.config import load_config

    settings = load_config().get("memory") or {}
    answer = {}
    for which, (name, limit, usual) in MEMORIES.items():
        text = read(home() / "memories" / name)
        answer[which] = {"text": text, "hash": digest(text), "limit": int(settings.get(limit) or usual)}
    return answer


def set_memory(asked):
    which = asked.get("which")
    if which not in MEMORIES:
        raise Refused("That isn't a part of its memory.")
    held = memory({})[which]
    text = str(asked.get("text") or "").strip()
    if len(text) > max(held["limit"], len(held["text"])):
        raise Refused(f"That is {len(text)} characters. Hermes keeps up to {held['limit']} here.")
    path = home() / "memories" / MEMORIES[which][0]
    path.parent.mkdir(parents=True, exist_ok=True)

    def save():
        same_text(asked, read(path), "Its memory")
        no_marks(text, held["text"])
        replace(path, text)

    try:
        from tools.memory_tool import MemoryStore

        lock = MemoryStore._file_lock
    except (ImportError, AttributeError):
        save()
    else:
        with lock(path):
            save()
    return memory({})


# -------------------------------------------------------------------- skills


def skills(_asked):
    from hermes_cli.config import load_config
    from hermes_cli.skills_config import get_disabled_skills
    from tools.skills_tool import _find_all_skills

    off = get_disabled_skills(load_config())
    left, found = ROOM, []
    for skill in sorted(_find_all_skills(skip_disabled=True), key=lambda skill: str(skill.get("name")).lower()):
        item = {
            "id": str(skill.get("name")),
            "about": " ".join(str(skill.get("description") or "").split())[:140],
            "group": skill.get("category"),
            "on": skill.get("name") not in off,
        }
        left -= len(json.dumps(item))
        if left < 0:
            return {"skills": found, "more": True}
        found.append(item)
    return {"skills": found}


def set_skill(asked):
    need_unmanaged()
    from hermes_cli.config import load_config
    from hermes_cli.skills_config import get_disabled_skills, save_disabled_skills

    name = str(asked.get("id") or "")
    if not any(skill["id"] == name for skill in skills({})["skills"]):
        raise Refused("It has no skill by that name any more.")
    config = load_config()
    off = set(get_disabled_skills(config))
    (off.discard if asked.get("on") else off.add)(name)
    save_disabled_skills(config, off)
    return {"id": name, "on": bool(asked.get("on"))}


# ---------------------------------------------------------------------- jobs


def job_view(job, whole=False):
    schedule = job.get("schedule") or {}
    latest = job.get("latest_execution") or {}
    prompt = str(job.get("prompt") or "")
    paused = not job.get("enabled", True) or job.get("state") == "paused"
    return {
        "id": str(job.get("id")),
        "name": str(job.get("name") or "")[:200],
        "prompt": prompt if whole else prompt[:300],
        "schedule": str(job.get("schedule_display") or schedule.get("display") or schedule.get("expr") or ""),
        "paused": paused,
        "nextRunAt": None if paused else job.get("next_run_at"),
        "lastRunAt": job.get("last_run_at"),
        "lastFailed": (job.get("last_status") or latest.get("status")) in ("error", "failed"),
        "lastProblem": " ".join(str(job.get("last_error") or "").split())[:300] or None,
        "delivers": str(job.get("deliver") or "local")[:200],
    }


def jobs(asked):
    from cron.jobs import get_job, list_jobs

    if asked.get("id"):
        job = get_job(str(asked["id"]))
        if not job:
            raise Refused("That job is gone.")
        return {"job": job_view(job, whole=True)}
    left, found = ROOM, []
    for job in list_jobs(include_disabled=True):
        item = job_view(job)
        left -= len(json.dumps(item))
        if left < 0:
            return {"jobs": found, "more": True}
        found.append(item)
    return {"jobs": found}


def set_job(asked):
    from cron import jobs as cron

    what, reference = asked.get("do"), str(asked.get("id") or "")
    fields = {}
    for field in ("name", "prompt", "schedule"):
        if asked.get(field) is not None:
            fields[field] = str(asked[field]).strip()
            no_marks(fields[field], "")
    if what == "create":
        if not fields.get("prompt") or not fields.get("schedule"):
            raise Refused("Say what it should do and when.")
        conversation = re.sub(r"[^0-9a-fA-F-]", "", str(asked.get("conversationId") or ""))
        job = cron.create_job(
            fields["prompt"],
            fields["schedule"],
            name=fields.get("name") or None,
            deliver=f"agent_workspace:{conversation}" if conversation else "local",
        )
    elif what == "change":
        before = cron.get_job(reference)
        if before and "schedule" in fields and fields["schedule"] == job_view(before)["schedule"]:
            # As shown, not a new time: a one-off's words can't be read back.
            del fields["schedule"]
        job = cron.update_job(reference, fields)
    elif what == "pause":
        job = cron.pause_job(reference, "Paused in Agent Workspace")
    elif what == "resume":
        job = cron.resume_job(reference)
    elif what == "run":
        job = cron.trigger_job(reference)
    elif what == "remove":
        if not cron.remove_job(reference):
            raise Refused("That job is gone.")
        return {"removed": reference}
    else:
        raise Refused("That can't be done with a job.")
    if not job:
        raise Refused("That job is gone.")
    return {"job": job_view(job, whole=True)}


# ------------------------------------------------------------- the connection


def profile(_asked):
    """What the link needs to know to start with."""
    from hermes_cli.config import load_config, load_env

    env = load_env()
    config = load_config()
    enabled = (config.get("plugins") or {}).get("enabled")
    platform, running = {}, False
    try:
        from gateway.status import read_runtime_status
        from hermes_cli.profiles import _check_gateway_running

        running = bool(_check_gateway_running(home()))
        platform = ((read_runtime_status() or {}).get("platforms") or {}).get("agent_workspace") or {}
    except Exception:  # noqa: BLE001 - what it says of its gateway is extra
        pass
    return {
        "managedBy": managed_by(),
        "url": env.get("AGENT_WORKSPACE_MCP_URL") or os.environ.get("AGENT_WORKSPACE_MCP_URL"),
        "token": env.get("AGENT_WORKSPACE_TOKEN") or os.environ.get("AGENT_WORKSPACE_TOKEN"),
        "pluginOn": isinstance(enabled, list) and PLUGIN in enabled,
        "service": as_service(),
        "running": running,
        "connected": running and platform.get("state") == "connected",
        "problem": (" ".join(str(platform.get("error_message") or "").split())[:300] or None) if running else None,
    }


def as_service():
    """Whether something on the computer starts this profile's gateway."""
    try:
        from hermes_cli import gateway
        from hermes_cli.service_manager import detect_service_manager

        kind = detect_service_manager()
        if kind == "s6":
            return True
        if kind == "launchd":
            return gateway.get_launchd_plist_path().exists()
        return gateway.supports_systemd_services() and any(
            gateway.get_systemd_unit_path(system=system).exists() for system in (False, True)
        )
    except Exception:  # noqa: BLE001 - another version of Hermes: asked the usual way
        return True


def connect(asked):
    """Signs the profile in: its settings, its plugin and its tools."""
    need_unmanaged()
    from hermes_cli.config import load_config, load_env, save_config, save_env_value

    save_env_value("AGENT_WORKSPACE_MCP_URL", asked["url"])
    save_env_value("AGENT_WORKSPACE_TOKEN", asked["token"])
    if load_env().get("AGENT_WORKSPACE_TOKEN") != asked["token"]:
        raise Refused("Hermes didn't keep the sign-in: its .env file is managed by someone else.")
    config = load_config()
    plugins = config.setdefault("plugins", {})
    enabled = plugins.get("enabled")
    plugins["enabled"] = sorted({*(enabled if isinstance(enabled, list) else []), PLUGIN})
    if isinstance(plugins.get("disabled"), list):
        plugins["disabled"] = [name for name in plugins["disabled"] if name != PLUGIN]
    servers = config.setdefault("mcp_servers", {})
    if not any(isinstance(server, dict) and server.get("url") == asked["url"] for server in servers.values()):
        # The token stays in .env alone.
        servers[MCP_NAME] = {
            "url": "${AGENT_WORKSPACE_MCP_URL}",
            "headers": {"Authorization": "Bearer ${AGENT_WORKSPACE_TOKEN}"},
        }
    save_config(config)
    return {}


def disconnect(_asked):
    need_unmanaged()
    from hermes_cli.config import load_config, remove_env_value, save_config

    remove_env_value("AGENT_WORKSPACE_TOKEN")
    remove_env_value("AGENT_WORKSPACE_MCP_URL")
    config = load_config()
    plugins = config.get("plugins") or {}
    if isinstance(plugins.get("enabled"), list):
        plugins["enabled"] = [name for name in plugins["enabled"] if name != PLUGIN]
    (config.get("mcp_servers") or {}).pop(MCP_NAME, None)
    save_config(config)
    return {}


QUESTIONS = {
    "profile": profile,
    "connect": connect,
    "disconnect": disconnect,
    "model": model,
    "set_model": set_model,
    "personality": personality,
    "set_personality": set_personality,
    "memory": memory,
    "set_memory": set_memory,
    "skills": skills,
    "set_skills": set_skill,
    "jobs": jobs,
    "set_jobs": set_job,
}


def main():
    asked = json.load(sys.stdin)
    try:
        answer = {"answer": QUESTIONS[asked["ask"]](asked)}
    except Refused as error:
        answer = {"refused": str(error)}
    except ValueError as error:
        # Hermes's own words for a schedule or a name it can't take.
        answer = {"refused": " ".join(str(error).split())[:300]}
    except Exception as error:  # noqa: BLE001 - the link says it as a refusal
        answer = {"failed": f"{type(error).__name__}: {error}"[:300]}
    print("\n" + ANSWER + json.dumps(answer), flush=True)


if __name__ == "__main__":
    main()
