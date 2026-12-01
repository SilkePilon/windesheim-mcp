"""Windesheim MCP: één login (ADFS + 2FA) voor Ans en Brightspace.

Login in twee stappen zodat de 2FA meteen in de chat kan:
  login_start  -> start headless login, geeft het nummer terug (ook als desktopmelding),
                  of meldt `code_nodig` als Windesheim om een verificatiecode vraagt
  login_wait   -> wacht tot de gebruiker op de telefoon heeft goedgekeurd
  login_code   -> geeft de verificatiecode (TOTP) door en wacht tot de login klaar is
Ans-tools: ans_*. Brightspace-tools: bs_* (zie brightspace/tools.py).
"""
from __future__ import annotations

import asyncio
import logging
import re
import sys
from pathlib import Path

from mcp.server.fastmcp import Context

from . import auth
from .ans import COURSE_PATH, AnsClient, SessionExpired
from .brightspace.api import BrightspaceAPI
from .brightspace.tools import _get_app, mcp  # noqa: F401  (registreert bs_*-tools)

logging.basicConfig(stream=sys.stderr, level=logging.INFO)
log = logging.getLogger(__name__)

_login_task: asyncio.Task | None = None
_login_nummer: str | None = None
_login_code: asyncio.Future[str] | None = None  # open zolang ADFS op een verificatiecode wacht
_code_gevraagd = asyncio.Event()
_nummer_gezien = asyncio.Event()  # gezet zodra ADFS het 2FA-nummer toont
_ans: AnsClient | None = None
_ans_lock = asyncio.Lock()
_dash_cache: dict = {}


async def _ans_client() -> AnsClient:
    """Eén browser voor alle Ans-calls (snel); opnieuw opbouwen na login."""
    global _ans
    async with _ans_lock:
        if _ans is None:
            _ans = await AnsClient().__aenter__()
        return _ans


async def _ans_reset() -> None:
    global _ans
    async with _ans_lock:
        if _ans is not None:
            try:
                await _ans.__aexit__(None, None, None)
            finally:
                _ans = None


def _expired(e: Exception) -> str:
    return f"{e} Roep login_start aan (2FA-nummer op telefoon), daarna login_wait."


# ------------------------------------------------------------------ login

@mcp.tool(meta={"ui": {"resourceUri": "ui://windesheim/login.html"}})
async def login_start(ctx: Context) -> dict:
    """Start de Windesheim-login (Ans + Brightspace) headless met het wachtwoord uit de keyring.

    Vraagt Windesheim in plaats daarvan om een verificatiecode (6 cijfers uit een authenticator-app of
    hardwaretoken), dan komt er `code_nodig: true` terug: vraag de gebruiker om de code en geef die door met
    login_code. Gebruik alleen een code die de gebruiker zelf in de chat geeft.

    Anders geeft het binnen ~30 s het 2FA-NUMMER terug (`nummer`). BELANGRIJK: zet dat nummer direct en duidelijk in je
    antwoord aan de gebruiker, nog vóór je login_wait aanroept. Zonder dat nummer kan de gebruiker niet inloggen
    (hij tikt het in Microsoft Authenticator; er komt ook een desktopmelding). In T3 / Claude Desktop toont een
    loginkaart het nummer en wacht die zelf; anders daarna login_wait aanroepen. Het verzoek verloopt na ~60 s.
    Na te veel mislukte pogingen blokkeert Microsoft even ("limiet voor verificatiemethoden"): dan later opnieuw.
    """
    global _login_task, _login_nummer, _login_code
    if _login_task and not _login_task.done():
        if _wacht_op_code():
            return {"code_nodig": True, "bericht": "Login loopt al en wacht op de verificatiecode. Roep login_code aan."}
        if _login_nummer:
            return {"nummer": _login_nummer, "bericht": "Login loopt al. Roep login_wait aan."}
        return {"bezig": True, "bericht": "Login loopt al (nog geen nummer of codevraag). Roep login_wait aan."}
    _login_nummer = None
    _login_code = None
    gezien = asyncio.Event()

    def on_number(n: str) -> None:
        global _login_nummer
        _login_nummer = n
        _nummer_gezien.set()
        gezien.set()

    async def vraag_code() -> str:
        global _login_code
        _login_code = asyncio.get_running_loop().create_future()
        _code_gevraagd.set()
        gezien.set()
        return await _login_code

    _code_gevraagd.clear()
    _nummer_gezien.clear()
    await _ans_reset()
    _login_task = asyncio.create_task(auth.login(on_number, vraag_code=vraag_code))
    wacht = asyncio.create_task(gezien.wait())
    await asyncio.wait({_login_task, wacht}, timeout=45, return_when=asyncio.FIRST_COMPLETED)
    wacht.cancel()
    if _wacht_op_code():
        return {"code_nodig": True,
                "bericht": "Windesheim vraagt een verificatiecode (6 cijfers uit de authenticator-app). Vraag de "
                           "gebruiker om de code en roep login_code aan (binnen ~2 min)."}
    if _login_nummer:
        return {"nummer": _login_nummer,
                "bericht": f"2FA-NUMMER: {_login_nummer}. Toon dit nummer nu aan de gebruiker: die tikt het in "
                           "Microsoft Authenticator en keurt goed (binnen ~60 s). Roep daarna login_wait aan "
                           "(een loginkaart in T3 / Claude Desktop doet dat zelf)."}
    if _login_task.done():
        try:
            _login_task.result()
        except Exception as e:  # noqa: BLE001
            return {"ingelogd": False, "fout": str(e), "bericht": f"Login mislukt: {e}"}
        await _na_login(ctx)
        return {"ingelogd": True, "bericht": "Ingelogd zonder 2FA (sessie was nog geldig)."}
    return {"bezig": True,
            "bericht": "Nog geen nummer na 45 s; de login loopt nog. Roep login_wait aan of bekijk "
                       "~/.local/state/windesheim-mcp/debug/."}


def _wacht_op_code() -> bool:
    return bool(_login_task and not _login_task.done() and _login_code and not _login_code.done())


async def _na_login(ctx: Context) -> None:
    app = _get_app(ctx)
    if app.api:
        await app.api.close()
    app.api = BrightspaceAPI(app.config, auth.cookies("leren.windesheim.nl"))
    await _ans_reset()
    _dash_cache.clear()


@mcp.tool()
async def login_wait(ctx: Context, timeout_s: int = 150, nummer: str | None = None) -> dict:
    """Wacht tot de login van login_start klaar is (gebruiker heeft op de telefoon goedgekeurd).

    Komt er onderweg alsnog een 2FA-nummer (`nummer`) of een vraag om een verificatiecode (`code_nodig`), dan
    komt dit meteen terug in plaats van na de time-out: toon het nummer / vraag de code en roep daarna opnieuw aan.
    `nummer`: het nummer dat de gebruiker al ziet (standaard: het laatst bekende); een ander nummer komt meteen terug.
    """
    if not _login_task:
        return {"ingelogd": False, "bericht": "Geen login bezig. Roep login_start aan."}
    if _wacht_op_code():
        return {"ingelogd": False, "code_nodig": True, "bericht": "De login wacht op de verificatiecode. Roep login_code aan."}
    nummer_bekend = nummer if nummer is not None else _login_nummer
    # geen await tussen deze controle en clear(): on_number kan er niet tussendoor
    if not (_login_nummer and _login_nummer != nummer_bekend):
        _nummer_gezien.clear()
        signalen = {asyncio.create_task(_code_gevraagd.wait()), asyncio.create_task(_nummer_gezien.wait())}
    else:
        signalen = set()
    try:
        if signalen:
            await asyncio.wait({_login_task, *signalen}, timeout=timeout_s, return_when=asyncio.FIRST_COMPLETED)
    finally:
        for s in signalen:
            s.cancel()
    if not _login_task.done():
        if _wacht_op_code():
            return {"ingelogd": False, "code_nodig": True, "bericht": "De login wacht op de verificatiecode. Roep login_code aan."}
        if _login_nummer and _login_nummer != nummer_bekend:
            return {"ingelogd": False, "bezig": True, "nummer": _login_nummer,
                    "bericht": f"2FA-NUMMER: {_login_nummer}. Toon dit nummer nu aan de gebruiker (Microsoft "
                               "Authenticator, binnen ~60 s) en roep daarna login_wait aan."}
        if not _login_nummer:
            return {"ingelogd": False, "bezig": True, "bericht": "De login loopt nog. Roep login_wait nogmaals aan."}
        return {"ingelogd": False, "bezig": True,
                "bericht": f"Nog niet goedgekeurd (nummer {_login_nummer}). Roep login_wait nogmaals aan."}
    try:
        _login_task.result()
    except Exception as e:  # noqa: BLE001
        return {"ingelogd": False, "fout": str(e), "bericht": f"Login mislukt: {str(e).rstrip('.')}. Probeer login_start opnieuw."}
    await _na_login(ctx)
    return {"ingelogd": True, "bericht": "Ingelogd op Ans en Brightspace."}


@mcp.tool()
async def login_code(ctx: Context, code: str, timeout_s: int = 60) -> dict:
    """Geef de verificatiecode (6 cijfers uit de authenticator-app of hardwaretoken) door aan een login die
    login_start heeft gestart en die `code_nodig` meldde. Wacht daarna tot de login klaar is.

    Gebruik alleen een code die de gebruiker zelf in de chat heeft gegeven; nooit raden of hergebruiken.
    """
    if not _wacht_op_code():
        return {"ingelogd": False, "bericht": "Er wacht geen login op een code. Roep login_start aan."}
    loop = asyncio.get_running_loop()
    eind = loop.time() + timeout_s
    _code_gevraagd.clear()
    _login_code.set_result(code.strip())
    nieuwe_vraag = asyncio.create_task(_code_gevraagd.wait())
    await asyncio.wait({_login_task, nieuwe_vraag}, timeout=timeout_s, return_when=asyncio.FIRST_COMPLETED)
    nieuwe_vraag.cancel()
    if _wacht_op_code():
        # ADFS vraagt na een foute/verlopen code opnieuw, maar ook bij een tweede ronde (bv. Brightspace)
        return {"ingelogd": False, "code_nodig": True, "opnieuw": True,
                "bericht": "Windesheim vraagt (opnieuw) een verificatiecode: de vorige werd niet geaccepteerd, of er "
                           "is nog een code nodig. Vraag de gebruiker om de nieuwste code en roep login_code aan."}
    # alleen de resterende tijd wachten, niet nog eens de volle timeout_s
    rest = eind - loop.time()
    if not _login_task.done() and rest < 1:
        return {"ingelogd": False, "bezig": True,
                "bericht": "Code doorgegeven; de login loopt nog. Roep login_wait aan."}
    return await login_wait(ctx, timeout_s=max(1, int(rest)))


@mcp.tool()
async def status(ctx: Context) -> dict:
    """Controleer of de Ans- en Brightspace-sessie nog geldig zijn (zonder in te loggen)."""
    uit = {"ans": False, "brightspace": False}
    app = _get_app(ctx)
    try:
        api = app.api or BrightspaceAPI(app.config, auth.cookies("leren.windesheim.nl"))
        uit["brightspace"] = await api.test_auth()
        app.api = api if uit["brightspace"] else app.api
    except Exception:  # noqa: BLE001
        pass
    try:
        c = await _ans_client()
        await c.get(f"{COURSE_PATH}/assignments")
        uit["ans"] = True
    except (SessionExpired, Exception):  # noqa: BLE001
        await _ans_reset()
    return uit


# ------------------------------------------------------------------ Ans

@mcp.tool()
async def ans_assignments(vak: str | None = None) -> list[dict] | str:
    """Alle Ans-opdrachten en toetsen van de cursus: id, naam, vak (IN/OP/SO/GI/SB/HI), dp, type,
    status, start en deadline (YYYY-MM-DD HH:MM). Filter optioneel op vak-code."""
    try:
        lijst = await (await _ans_client()).assignments()
    except SessionExpired as e:
        await _ans_reset()
        return _expired(e)
    uit = [o.__dict__ for o in lijst]
    return [o for o in uit if not vak or o["vak"] == vak.upper()]


@mcp.tool()
async def ans_result(assignment_id: int, details: bool = True) -> dict | str:
    """Resultaat van één Ans-opdracht: status (beoordeeld/open), ingeleverd_op, punten/max/percentage,
    per criterium score + gekozen rubric-niveau + niveau-omschrijving + eventuele docentfeedback,
    en ingeleverde bestanden (met download-url). details=False: alleen totalen en criteria-scores."""
    try:
        r = await (await _ans_client()).result(assignment_id, details=details)
    except SessionExpired as e:
        await _ans_reset()
        return _expired(e)
    d = r.dict()
    if details:
        for c in d["criteria"]:
            gekozen = [n for n in c["niveaus"] if n["gekozen"]]
            c["niveau"] = gekozen[0]["naam"] if gekozen else ""
            c["niveau_omschrijving"] = gekozen[0]["omschrijving"] if gekozen else ""
            c["feedback"] = [f for f in c["feedback"] if f.strip() and f != c["titel"] and not re.match(r"^\S+ - ", f)]
    return d


@mcp.tool()
async def ans_results_overview() -> list[dict] | str:
    """Overzicht van alle beoordeelde inleveropdrachten: vak, dp, punten/max, percentage, ingeleverd_op."""
    try:
        c = await _ans_client()
        uit = []
        for o in await c.assignments():
            if o.type != "Inleveropdracht":
                continue
            r = await c.result(o.id, details=False)
            uit.append({"id": o.id, "vak": o.vak, "dp": o.dp, "titel": o.titel, "deadline": o.deadline,
                        "status": r.status, "punten": r.punten, "max": r.max, "percentage": r.percentage,
                        "ingeleverd_op": r.ingeleverd_op,
                        "criteria": [f"{x.code} {x.titel}: {x.score}/{x.max}" for x in r.criteria]})
        return uit
    except SessionExpired as e:
        await _ans_reset()
        return _expired(e)


@mcp.tool()
async def ans_download_submission(assignment_id: int, save_dir: str) -> list[str] | str:
    """Download je ingeleverde bestand(en) van een opdracht naar save_dir (absoluut pad). Overschrijft nooit."""
    doel = Path(save_dir).expanduser()
    if not doel.is_absolute():
        return "save_dir moet een absoluut pad zijn."
    try:
        c = await _ans_client()
        r = await c.result(assignment_id, details=False)
        if r.result_id:
            _, fh = await c.get(f"{COURSE_PATH}/assignments/{assignment_id}/results/{r.result_id}/files")
            from .ans import parse_files
            r.bestanden = parse_files(fh)
        paden = []
        for f in r.bestanden:
            if f.get("url"):
                paden.append(str(await c.download(f["url"], doel / f["naam"])))
        return paden or "Geen downloadbare bestanden gevonden."
    except SessionExpired as e:
        await _ans_reset()
        return _expired(e)


@mcp.tool()
async def ans_upload(assignment_id: int, file_path: str, confirm: bool = False) -> str:
    """Upload een bestand naar een OPEN Ans-inleveropdracht (nog NIET definitief ingeleverd).
    Vereist confirm=true, en alleen nadat de gebruiker in de chat expliciet akkoord gaf.
    Definitief inleveren is een aparte stap: ans_inleveren."""
    if not confirm:
        return "Niet geüpload: confirm=true vereist (vraag eerst expliciet akkoord aan de gebruiker)."
    pad = Path(file_path).expanduser()
    if not pad.is_file():
        return f"Bestand bestaat niet: {pad}"
    try:
        c = await _ans_client()
        page = await c.ctx.new_page()
        try:
            await page.goto(f"https://ans.app{COURSE_PATH}/assignments/{assignment_id}/uploads", wait_until="networkidle")
            if "/uploads" not in page.url:
                return f"Geen open uploadpagina (staat op {page.url}). Opdracht gesloten of al beoordeeld?"
            # De bestandsnaam verschijnt al in de dropzone vóór de upload klaar is: wacht op Ans' eigen
            # POST /uploads (na de upload naar de objectstore) en controleer daarna na herladen.
            async with page.expect_response(
                    lambda r: r.request.method == "POST" and r.url.split("?")[0].rstrip("/") == "https://ans.app/uploads",
                    timeout=300_000) as antwoord:
                async with page.expect_file_chooser() as fc:
                    await page.click("[data-js-add-file]")
                await (await fc.value).set_files(str(pad))
            if (await antwoord.value).status >= 400:
                return f"Upload mislukt (Ans gaf status {(await antwoord.value).status})."
            await page.reload(wait_until="networkidle")
            if pad.name not in await page.inner_text("main"):
                return "Upload niet terug te zien op Ans na herladen; probeer opnieuw."
            return f"Geüpload: {pad.name} (nog niet definitief ingeleverd; gebruik ans_inleveren)."
        finally:
            await page.close()
    except SessionExpired as e:
        await _ans_reset()
        return _expired(e)


@mcp.tool()
async def ans_inleveren(assignment_id: int, confirm: bool = False) -> str:
    """DEFINITIEF inleveren (Ans-knop 'Inleveren', onomkeerbaar). Alleen met confirm=true en nadat de
    gebruiker in de chat expliciet 'ja, inleveren' zei. Controleer eerst met ans_result welke bestanden klaarstaan."""
    if not confirm:
        return "Niet ingeleverd: confirm=true vereist (onomkeerbaar; vraag expliciet akkoord)."
    try:
        c = await _ans_client()
        page = await c.ctx.new_page()
        try:
            await page.goto(f"https://ans.app{COURSE_PATH}/assignments/{assignment_id}/uploads", wait_until="networkidle")
            knop = page.locator("button[data-js-submit]")
            if not await knop.count() or await knop.is_disabled():
                return "Inleverknop niet beschikbaar (geen bestand geüpload of al ingeleverd)."
            page.once("dialog", lambda d: asyncio.ensure_future(d.accept()))  # oude variant: browser-confirm
            await knop.click()
            # Ans toont (data-confirm) een eigen venster "Weet je zeker ...?" met de knop Bevestigen
            bevestig = page.get_by_role("button", name=re.compile(r"^(Bevestigen|Confirm)$"))
            try:
                await bevestig.first.wait_for(state="visible", timeout=10_000)
                await bevestig.first.click()
            except Exception:  # noqa: BLE001 - geen eigen venster: browser-confirm is al geaccepteerd
                pass
            await page.wait_for_load_state("networkidle")
            await page.reload(wait_until="networkidle")
            if not re.search(r"\bIngeleverd\b|\bSubmitted\b", await page.inner_text("main")):
                return "Inleveren niet bevestigd door Ans; controleer met ans_result."
            return "Ingeleverd (Ans toont 'Ingeleverd')."
        finally:
            await page.close()
    except SessionExpired as e:
        await _ans_reset()
        return _expired(e)


from . import ui_tools  # noqa: E402,F401  (UI-resources + UI-tools)


def main() -> None:
    mcp.run()


if __name__ == "__main__":
    main()
