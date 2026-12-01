"""Headless Windesheim-login (ADFS sts.windesheim.nl + 2FA) voor Ans en Brightspace.

Instellingen: omgevingsvariabelen, of ~/.config/windesheim-mcp/config.env (zie `windesheim-setup`).
Wachtwoord komt uit de keyring van het systeem (Linux: secret-tool, macOS: Keychain), of uit
WINDESHEIM_PASSWORD als er geen keyring is.
Het 2FA-nummer gaat naar de gebruiker via een desktopmelding, de terminal en de callback `on_number`.
Vraagt ADFS om een verificatiecode (TOTP uit een authenticator-app of hardwaretoken), dan haalt de
login die op via de callback `vraag_code` en vult hem in.
Cookies van beide sites -> STATE (0600). Verdere calls gebruiken alleen die cookies.
"""
from __future__ import annotations

import asyncio
import json
import logging
import os
import re
import subprocess
import sys
import time
from collections.abc import Awaitable, Callable
from pathlib import Path
from urllib.parse import urlparse

from dotenv import load_dotenv

CONFIG_DIR = Path(os.environ.get("WINDESHEIM_CONFIG_DIR", Path.home() / ".config/windesheim-mcp"))
CONFIG = CONFIG_DIR / "config.env"
load_dotenv(CONFIG, override=False)  # echte omgevingsvariabelen gaan voor

os.environ.setdefault("MOZ_ENABLE_WAYLAND", "0")  # Playwright-Firefox crasht op GNOME-Wayland
from playwright.async_api import Error as PlaywrightError  # noqa: E402
from playwright.async_api import Page, async_playwright  # noqa: E402

log = logging.getLogger(__name__)

KEYRING_SERVICE = "windesheim-mcp"
ACCOUNT = os.environ.get("WINDESHEIM_ACCOUNT", "").strip()
STATE_DIR = Path(os.environ.get("WINDESHEIM_STATE_DIR", Path.home() / ".local/state/windesheim-mcp"))
STATE = STATE_DIR / "state.json"
DEBUG_DIR = STATE_DIR / "debug"
ANS = "https://ans.app"
BS = os.environ.get("BRIGHTSPACE_URL", "https://leren.windesheim.nl")
ADFS_HOST = "sts.windesheim.nl"
IDP_NAAM = "Hogeschool Windesheim"
MFA_TIMEOUT_S = 150

CODE_SELECTOR = "#verificationCodeInput"  # ADFS-pagina "Voer de verificatiecode ... in"
CODE_KNOP = "#signInButton"
CODE_POGINGEN = 3

VraagCode = Callable[[], Awaitable[str]]

NUMMER_SELECTORS = ["#validationEntropyNumber", "#displaySign", ".displaySign", "[id*='ntropy']", "[class*='ntropy']"]


class LoginError(RuntimeError):
    pass


def _state_dir() -> None:
    STATE_DIR.mkdir(parents=True, exist_ok=True, mode=0o700)
    DEBUG_DIR.mkdir(exist_ok=True, mode=0o700)


def account() -> str:
    if not ACCOUNT:
        raise LoginError(f"Geen account ingesteld. Draai `windesheim-setup` of zet WINDESHEIM_ACCOUNT in {CONFIG}.")
    return ACCOUNT


def _keyring_cmd(actie: str) -> list[str]:
    if sys.platform == "darwin":
        basis = ["security", f"{actie}-generic-password", "-s", KEYRING_SERVICE, "-a", account()]
        return basis + (["-w"] if actie == "find" else ["-U", "-w"])
    if actie == "find":
        return ["secret-tool", "lookup", "service", KEYRING_SERVICE, "account", account()]
    return ["secret-tool", "store", "--label=Windesheim (windesheim-mcp)", "service", KEYRING_SERVICE, "account", account()]


def wachtwoord() -> str:
    try:
        pw = subprocess.run(_keyring_cmd("find"), capture_output=True, text=True, check=True, timeout=30).stdout
    except (subprocess.CalledProcessError, FileNotFoundError, subprocess.TimeoutExpired):
        pw = ""
    pw = pw.rstrip("\n") or os.environ.get("WINDESHEIM_PASSWORD", "")
    if not pw:
        raise LoginError("Geen wachtwoord gevonden in de keyring (service windesheim-mcp). Draai `windesheim-setup`.")
    return pw


def bewaar_wachtwoord(pw: str) -> None:
    cmd = _keyring_cmd("add")
    if sys.platform == "darwin":
        subprocess.run(cmd + [pw], check=True, timeout=30, capture_output=True)
    else:
        subprocess.run(cmd, input=pw, text=True, check=True, timeout=30, capture_output=True)


def notify(titel: str, tekst: str) -> None:
    if sys.platform == "darwin":
        cmd = ["osascript", "-e", f'display notification "{tekst}" with title "{titel}"']
    else:
        cmd = ["notify-send", "-u", "critical", "-a", "Windesheim MCP", titel, tekst]
    try:
        subprocess.run(cmd, timeout=5, check=False, capture_output=True)
    except (FileNotFoundError, subprocess.TimeoutExpired):
        pass


def host(url: str) -> str:
    return urlparse(url).hostname or ""


async def _debug(page: Page, naam: str) -> None:
    try:
        await page.screenshot(path=str(DEBUG_DIR / f"{int(time.time())}-{naam}.png"))
        (DEBUG_DIR / f"{int(time.time())}-{naam}.txt").write_text(page.url + "\n\n" + await page.inner_text("body"))
    except Exception:  # noqa: BLE001 - debug mag nooit de login breken
        pass


async def _vind_nummer(page: Page) -> str | None:
    for sel in NUMMER_SELECTORS:
        el = await page.query_selector(sel)
        if el and await el.is_visible():
            t = (await el.inner_text()).strip()
            if re.fullmatch(r"\d{1,3}", t):
                return t
    # terugval: los getal van 2 cijfers op een regel, op een pagina die over de app/verificatie gaat
    body = await page.inner_text("body")
    if re.search(r"authenticator|goedkeuren|approve|nummer|number|verif", body, re.I):
        for regel in body.splitlines():
            if re.fullmatch(r"\s*\d{2}\s*", regel):
                return regel.strip()
    return None


async def _code_veld(page: Page) -> tuple[bool, bool]:
    """(zichtbaar, leeg) voor het veld van de verificatiecode op de ADFS-pagina."""
    veld = await page.query_selector(CODE_SELECTOR)
    if not (veld and await veld.is_visible()):
        return False, False
    return True, not await veld.input_value()


async def _adfs(page: Page, on_number: Callable[[str], None], vraag_code: VraagCode | None = None) -> None:
    """Vul ADFS-formulier in (als dat er staat) en wacht tot de pagina ADFS verlaat.

    Twee soorten 2FA: een nummer om in Microsoft Authenticator goed te keuren (`on_number`), of een
    verificatiecode die de gebruiker intikt (`vraag_code`).
    """
    if await page.query_selector("#passwordInput"):
        user = await page.query_selector("#userNameInput")
        if user and not (await user.input_value()):
            await user.fill(account())
        await page.fill("#passwordInput", wachtwoord())
        await _debug(page, "adfs-form")
        await page.click("#submitButton")
    genoemd = False
    code_pogingen = 0
    eind = time.monotonic() + MFA_TIMEOUT_S
    vorige = ""
    while time.monotonic() < eind:
        await asyncio.sleep(1)
        if host(page.url) != ADFS_HOST:
            return
        try:
            fout_el = await page.query_selector("#errorText")
            fout = (await fout_el.inner_text()).strip() if fout_el else ""
            code_zichtbaar, code_leeg = await _code_veld(page)
        except PlaywrightError:  # pagina navigeert net (bv. 2FA goedgekeurd)
            continue
        if page.url != vorige:
            vorige = page.url
            await _debug(page, "adfs")
        # Een foute of verlopen code geeft de codepagina opnieuw, met een melding in #errorText:
        # dat is een nieuwe poging, geen harde weigering.
        if fout and not code_zichtbaar:
            await _debug(page, "adfs-fout")
            raise LoginError(f"ADFS weigert: {fout}")
        if code_zichtbaar and (code_leeg or fout):
            if vraag_code is None:
                raise LoginError("Windesheim vraagt een verificatiecode, maar deze login kan er geen opvragen.")
            if code_pogingen >= CODE_POGINGEN:
                await _debug(page, "adfs-fout")
                raise LoginError(f"Verificatiecode {CODE_POGINGEN} keer niet geaccepteerd"
                                 + (f": {fout}" if fout else "."))
            code_pogingen += 1
            await _debug(page, "code")
            notify("Windesheim 2FA", "Voer de verificatiecode uit je authenticator-app in.")
            try:
                code = await asyncio.wait_for(vraag_code(), timeout=max(eind - time.monotonic(), 1))
            except asyncio.TimeoutError:
                break
            await page.fill(CODE_SELECTOR, re.sub(r"\s", "", code))
            # wacht tot ADFS de code verwerkt heeft, anders lijkt de oude foutmelding een nieuwe weigering
            try:
                async with page.expect_navigation(timeout=30_000):
                    await page.click(CODE_KNOP)
            except PlaywrightError:
                pass
            continue
        if not genoemd:
            try:
                n = await _vind_nummer(page)
            except PlaywrightError:
                continue
            if n:
                genoemd = True
                await _debug(page, "nummer")
                notify(f"Windesheim 2FA: {n}", f"Typ {n} in de Authenticator-app op je telefoon en keur goed.")
                on_number(n)
    await _debug(page, "adfs-timeout")
    raise LoginError("2FA niet afgerond binnen de tijd.")


async def _ans(page: Page, on_number: Callable[[str], None], vraag_code: VraagCode | None = None) -> None:
    await page.goto(f"{ANS}/users/sign_in", wait_until="domcontentloaded")
    if "sign_in" not in page.url:
        return  # al ingelogd
    await page.get_by_role("button", name=re.compile("school", re.I)).first.click()
    # met opgeslagen sessie onthoudt Ans de school en gaat direct door naar ADFS
    idp = page.get_by_text(IDP_NAAM, exact=True)
    for _ in range(40):
        if host(page.url) == ADFS_HOST:
            break
        if await idp.count() and await idp.first.is_visible():
            await idp.first.click()
            break
        await asyncio.sleep(0.5)
    for _ in range(60):
        await asyncio.sleep(0.5)
        if host(page.url) == ADFS_HOST or (host(page.url) == "ans.app" and "sign_in" not in page.url):
            break
    if host(page.url) == ADFS_HOST:
        await _adfs(page, on_number, vraag_code)
    for _ in range(60):
        if host(page.url) == "ans.app" and "sign_in" not in page.url and "/users/" not in page.url:
            return
        await asyncio.sleep(0.5)
    await _debug(page, "ans-fail")
    raise LoginError(f"Ans-login niet afgerond (staat op {page.url.split('?')[0]})")


async def _brightspace(page: Page, on_number: Callable[[str], None], vraag_code: VraagCode | None = None) -> None:
    await page.goto(f"{BS}/d2l/login", wait_until="domcontentloaded")
    eind = time.monotonic() + 90
    geklikt = False
    while time.monotonic() < eind:
        u = page.url
        h = host(u)
        if h == host(BS) and urlparse(u).path.startswith("/d2l/home"):
            return
        if h == host(BS) and "/d2l/login" in u and not geklikt:
            link = await page.query_selector("a[href*='saml/initiate-login'], a[href*='surfconext']")
            if link:
                geklikt = True
                await link.click()
        elif h.endswith("surfconext.nl"):
            idp = page.get_by_text(IDP_NAAM, exact=True)
            if await idp.count():
                await idp.first.click()
        elif h == ADFS_HOST:
            await _adfs(page, on_number, vraag_code)
        await asyncio.sleep(0.5)
    await _debug(page, "bs-fail")
    raise LoginError(f"Brightspace-login niet afgerond (staat op {page.url.split('?')[0]})")


async def login(on_number: Callable[[str], None] = lambda n: None, ans: bool = True, brightspace: bool = True,
                vraag_code: VraagCode | None = None) -> Path:
    """Volledige headless login. Geeft het pad van de opgeslagen state terug."""
    account()
    _state_dir()
    async with async_playwright() as p:
        browser = await p.firefox.launch(headless=True)
        ctx = await browser.new_context(
            storage_state=str(STATE) if STATE.exists() else None, locale="nl-NL", viewport={"width": 1280, "height": 900})
        page = await ctx.new_page()
        try:
            if ans:
                await _ans(page, on_number, vraag_code)
            if brightspace:
                await _brightspace(page, on_number, vraag_code)
            tmp = STATE.with_suffix(".tmp")
            os.close(os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600))
            await ctx.storage_state(path=str(tmp))
            os.replace(tmp, STATE)
        finally:
            await browser.close()
    return STATE


def cookies(domein: str) -> list[dict]:
    """Opgeslagen cookies (Playwright-formaat) voor een domein, bv. 'ans.app' of 'leren.windesheim.nl'."""
    if not STATE.exists():
        return []
    data = json.loads(STATE.read_text())
    return [c for c in data.get("cookies", []) if domein.endswith(c["domain"].lstrip("."))]


def _toon_nummer(n: str) -> None:
    print(f"\n  ┌──────────────────────────────┐\n  │   2FA-NUMMER:  {n:>3}           │\n"
          f"  └──────────────────────────────┘\n"
          f"  Open Microsoft Authenticator, tik {n} in en keur goed (binnen ~60 s).\n", flush=True)


async def _lees_regel(prompt: str) -> str:
    """Lees een regel van stdin zonder thread die bij een time-out blijft hangen (to_thread(input) blokkeert
    bij het afsluiten van asyncio.run tot er alsnog invoer komt)."""
    print(prompt, end="", flush=True)
    loop = asyncio.get_running_loop()
    regel: asyncio.Future[str] = loop.create_future()

    def zet(tekst: str) -> None:
        if not regel.done():
            regel.set_result(tekst)

    try:
        fd = sys.stdin.fileno()
        loop.add_reader(fd, lambda: zet(sys.stdin.readline()))
    except (NotImplementedError, ValueError, OSError, AttributeError):
        # bv. Windows (Proactor-loop): daemon-thread, die houdt het afsluiten niet tegen
        import threading

        def lees() -> None:
            tekst = sys.stdin.readline()
            try:
                loop.call_soon_threadsafe(zet, tekst)
            except RuntimeError:  # loop al gesloten na een time-out
                pass

        threading.Thread(target=lees, daemon=True).start()
        tekst = await regel
    else:
        try:
            tekst = await regel
        finally:
            loop.remove_reader(fd)
    if not tekst:
        raise LoginError("Geen invoer: stdin is gesloten.")
    return tekst.strip()


async def _vraag_code_cli() -> str:
    print("\n  Windesheim vraagt een verificatiecode (6 cijfers uit je authenticator-app).", flush=True)
    return await _lees_regel("  Verificatiecode: ")


def login_cli() -> None:
    """`windesheim-login`: inloggen vanuit de terminal; het 2FA-nummer verschijnt hier (en als melding)."""
    logging.basicConfig(level=logging.WARNING, stream=sys.stderr)
    args = set(sys.argv[1:])
    print("Inloggen bij Windesheim (Ans + Brightspace)... het 2FA-nummer of de vraag om een code verschijnt zo hieronder.",
          flush=True)
    try:
        pad = asyncio.run(login(_toon_nummer, ans="--alleen-bs" not in args, brightspace="--alleen-ans" not in args,
                                vraag_code=_vraag_code_cli))
    except LoginError as e:
        print(f"Login mislukt: {e}", file=sys.stderr)
        raise SystemExit(1) from e
    print(f"Ingelogd. Sessie: {pad}")


def setup_cli() -> None:
    """`windesheim-setup`: studentaccount in config.env zetten en wachtwoord in de keyring bewaren."""
    import getpass

    global ACCOUNT
    print(f"Windesheim MCP instellen (config: {CONFIG})\n")
    nr = input(f"Studentnummer of e-mailadres [{ACCOUNT or 's1234567'}]: ").strip() or ACCOUNT
    if not nr:
        raise SystemExit("Geen account opgegeven.")
    if "@" not in nr:
        nr = f"{nr.lower()}@student.windesheim.nl"
    ACCOUNT = nr
    CONFIG_DIR.mkdir(parents=True, exist_ok=True, mode=0o700)
    regels = [r for r in (CONFIG.read_text().splitlines() if CONFIG.exists() else [])
              if not r.startswith("WINDESHEIM_ACCOUNT=")]
    CONFIG.write_text("\n".join([f"WINDESHEIM_ACCOUNT={nr}", *regels]) + "\n")
    CONFIG.chmod(0o600)
    print(f"Account opgeslagen: {nr}")
    pw = getpass.getpass("Windesheim-wachtwoord (wordt in de keyring van je systeem bewaard): ")
    if pw:
        try:
            bewaar_wachtwoord(pw)
            print("Wachtwoord opgeslagen in de keyring.")
        except (subprocess.CalledProcessError, FileNotFoundError, subprocess.TimeoutExpired) as e:
            print(f"Kon het wachtwoord niet in de keyring zetten ({e}).\n"
                  f"Zet het dan als WINDESHEIM_PASSWORD=... in {CONFIG} (minder veilig).", file=sys.stderr)
    print("\nKlaar. Test de login met: windesheim-login")
