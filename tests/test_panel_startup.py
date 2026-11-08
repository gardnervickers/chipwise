"""A cold palette load must answer the panel's first request: listen before loading panel.html."""
import fnmatch
import importlib.util
import json
from pathlib import Path
import re
import sys
import tomllib
from urllib.parse import urlsplit
from urllib.request import url2pathname
from types import ModuleType, SimpleNamespace as NS

import pytest


def fails(failures,name):
    """Raise once per remaining count in failures[name], like a transient Fusion host error."""
    if failures and failures.get(name,0)>0:
        failures[name]-=1;raise RuntimeError(f"simulated {name} failure")


class HTMLEvent:
    def __init__(self,failures=None):self.handlers=[];self.failures=failures
    def add(self,handler):fails(self.failures,"bind");self.handlers.append(handler)
    def remove(self,handler):fails(self.failures,"remove");self.handlers.remove(handler)


def local_page(url):
    """Fusion's add() takes a local file (about:blank raises 'Invalid htmlFileURL argument')."""
    parts=urlsplit(url);path=Path(url2pathname(parts.path))
    if parts.scheme!="file" or not path.is_file():raise RuntimeError("3 : Invalid htmlFileURL argument")
    return path


class Palette:
    """Qt runs a page's scripts as soon as it is navigated to; panel.html's init sends 'workspace' at once."""
    def __init__(self,module,url,visible,dock_error):
        self.module=module;self.incomingFromHTML=HTMLEvent(module.state.failures);self.isValid=True;self.isVisible=visible
        self.dock_error=dock_error;self.docked=None;self.log=[];self.answers=[];self.unanswered=[]
        self._url=None;self.htmlFileURL=url
    @property
    def htmlFileURL(self):return self._url
    @htmlFileURL.setter
    def htmlFileURL(self,url):
        page=local_page(url)
        if page.name=="panel.html":fails(self.module.state.failures,"navigate")
        self._url=url;self.log.append(("url",page.name))
        if "<script" in page.read_text().lower():self.page_requests("workspace")
    def page_requests(self,action):
        # Fusion hands the request to the handlers bound right now; with none, the Promise never settles.
        if not self.incomingFromHTML.handlers:self.unanswered.append(action);return
        assert self.module.palette is self,"handler ran before the palette global was assigned"
        args=NS(action=action,data="{}",returnData=None)
        for handler in self.incomingFromHTML.handlers:handler.notify(args)
        self.answers.append((action,json.loads(args.returnData)))
    def __setattr__(self,name,value):
        if name=="isVisible" and "log" in self.__dict__:self.log.append(("visible",value))
        if name=="dockingState":
            self.log.append(("dock",value))
            if self.dock_error:raise RuntimeError("dock failed")
            name="docked"
        object.__setattr__(self,name,value)
    def deleteMe(self):fails(self.module.state.failures,"delete");self.isValid=False


@pytest.fixture
def addin(monkeypatch):
    adsk,core,cam,fusion=[ModuleType(name) for name in ("adsk","adsk.core","adsk.cam","adsk.fusion")]
    for name in ("ActiveSelectionEventHandler","ApplicationCommandEventHandler","DocumentEventHandler",
                 "CustomEventHandler","HTMLEventHandler","CommandCreatedEventHandler"):
        setattr(core,name,type(name,(),{}))
    core.PaletteDockingStates=NS(PaletteDockStateRight="right")
    state=NS(added=[],existing=None,dock_error=False,failures={})
    def add(palette_id,name,url,visible,*rest):
        local_page(url)
        palette=Palette(module,url,visible,state.dock_error);state.added.append((palette_id,url,visible,rest,palette))
        return palette
    palettes=NS(add=add,itemById=lambda palette_id:state.existing)
    app=NS(userInterface=NS(palettes=palettes),activeDocument=None)
    core.Application=NS(get=lambda:app)
    adsk.core,adsk.cam,adsk.fusion=core,cam,fusion
    for item in (adsk,core,cam,fusion):monkeypatch.setitem(sys.modules,item.__name__,item)
    source=Path(__file__).parents[1]/"fusion_addins/MymillCuttingData/MymillCuttingData.py"
    spec=importlib.util.spec_from_file_location("test_panel_startup_addin",source)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    module.workspace_snapshot=lambda:{"setups":[],"catalog":None}
    module.updates=[];module.update=lambda:module.updates.append("update")
    module.state=state
    yield module
    module.calculator.stop()


def test_bootstrap_page_is_a_packaged_local_file_with_nothing_to_run(addin):
    page=addin.root/"blank.html"
    assert page.is_file() and page.parent==(addin.root/"panel.html").parent
    html=page.read_text().lower()
    assert "<html" in html and "<script" not in html
    assert not re.search(r"\b(src|href|action)\s*=|https?:|url\(|@import",html),"blank page must not load anything"
    project=tomllib.loads((Path(__file__).parents[1]/"pyproject.toml").read_text())
    patterns=project["tool"]["setuptools"]["package-data"]["fusion_addins.MymillCuttingData"]
    assert any(fnmatch.fnmatch(page.name,pattern) for pattern in patterns)


def test_cold_load_answers_the_panels_first_request(addin):
    addin.show_panel()
    (palette_id,url,visible,rest,palette),=addin.state.added
    assert palette_id==addin.PALETTE_ID and url==(addin.root/"blank.html").as_uri() and visible is False
    assert addin.palette is palette and len(palette.incomingFromHTML.handlers)==1
    assert palette.unanswered==[]
    assert palette.answers==[("workspace",{"setups":[],"catalog":None})]
    assert palette.htmlFileURL.startswith((addin.root/"panel.html").as_uri()+"?v=")
    assert palette.log==[("url","blank.html"),("url","panel.html"),("visible",True),("dock","right")]
    assert palette.docked=="right"
    assert (palette.incomingFromHTML,palette.incomingFromHTML.handlers[0]) in addin.bindings


def test_docking_failure_keeps_a_visible_floating_panel_that_still_answers(addin,capsys):
    addin.state.dock_error=True
    addin.show_panel()
    palette=addin.palette
    assert palette.isVisible is True and palette.docked is None
    assert [entry[0] for entry in palette.log]==["url","url","visible","dock"]
    assert palette.unanswered==[] and [a for a,_ in palette.answers]==["workspace"]
    assert "keeping it floating" in capsys.readouterr().out


def test_reopen_shows_the_existing_palette_without_reloading_or_rebinding(addin):
    addin.show_panel();palette=addin.palette;bound=len(addin.bindings)
    palette.isVisible=False
    addin.show_panel()
    assert len(addin.state.added)==1 and addin.palette is palette and palette.isVisible is True
    assert len(addin.bindings)==bound and addin.updates==["update"]
    assert [a for a,_ in palette.answers]==["workspace"]


def test_stale_palette_from_an_earlier_instance_is_replaced_before_loading(addin):
    stale=NS(isValid=True,deleted=False)
    stale.deleteMe=lambda:setattr(stale,"deleted",True)
    addin.state.existing=stale
    addin.show_panel()
    assert stale.deleted and addin.palette is addin.state.added[0][4]
    assert addin.palette.unanswered==[]


def unrelated_binding(addin):
    event,handler=HTMLEvent(),NS();addin.bind(event,handler)
    return event,handler


def assert_reopen_initializes_cleanly(addin,unrelated):
    addin.show_panel()
    palette=addin.state.added[-1][4]
    assert addin.palette is palette and palette.unanswered==[]
    assert [a for a,_ in palette.answers]==["workspace"]
    assert palette.log==[("url","blank.html"),("url","panel.html"),("visible",True),("dock","right")]
    assert addin.bindings==[unrelated,(palette.incomingFromHTML,palette.incomingFromHTML.handlers[0])]


@pytest.mark.parametrize("step",["bind","navigate"])
def test_failed_initialization_drops_the_blank_palette_so_reopening_retries(addin,step):
    unrelated=unrelated_binding(addin)
    addin.state.failures[step]=1
    with pytest.raises(RuntimeError,match=f"simulated {step} failure"):addin.show_panel()
    failed=addin.state.added[0][4]
    assert addin.palette is None and failed.isValid is False
    assert failed.incomingFromHTML.handlers==[] and failed.log==[("url","blank.html")]
    assert addin.bindings==[unrelated] and unrelated[0].handlers==[unrelated[1]]
    assert_reopen_initializes_cleanly(addin,unrelated)
    assert len(addin.state.added)==2


def test_cleanup_failures_do_not_hide_the_original_startup_error(addin):
    unrelated=unrelated_binding(addin)
    addin.state.failures.update(navigate=1,remove=1,delete=1)
    with pytest.raises(RuntimeError,match="simulated navigate failure"):addin.show_panel()
    assert addin.palette is None and addin.bindings==[unrelated]
    assert addin.state.failures=={"navigate":0,"remove":0,"delete":0}
    assert_reopen_initializes_cleanly(addin,unrelated)
