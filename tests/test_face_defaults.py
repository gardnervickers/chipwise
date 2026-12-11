from dataclasses import replace

import pytest

from mymill_feeds.models import Range, ToolMaterialOverride
from mymill_feeds.profiles import default_constraints, load_machine_profile, load_material_profile, resolve_tool_by_id


def test_face_catalog_requires_explicit_data_or_tool_override():
    machine = load_machine_profile("mymill")
    material = load_material_profile("aluminum")
    tool = resolve_tool_by_id("face_mill_50mm_apkt1604")
    assert tool.family == "face_mill"
    with pytest.raises(ValueError, match="explicit"):
        default_constraints(machine, tool, material)
    override = ToolMaterialOverride(Range.fixed(300), Range.fixed(0.1))
    tool = replace(tool, material_overrides={"aluminum": override})
    assert default_constraints(machine, tool, material)[1] == Range.fixed(0.1)


def test_missing_face_data_does_not_abort_recipe_batch(tmp_path):
    import json
    from mymill_feeds.recipe_cli import main
    source=tmp_path/'tools.json'
    dest=tmp_path/'recipes.json'
    source.write_text(json.dumps({'data':[
        {'type':'face mill','BMC':'carbide','geometry':{'DC':50,'NOF':4,'LCF':12,'LB':48,'RE':.8}},
        {'type':'flat end mill','BMC':'carbide','geometry':{'DC':6.35,'NOF':3,'LCF':18,'LB':25}},
    ]}))
    assert main(['--input',str(source),'--output',str(dest),'--strategy','facing','--restarts','0']) == 0
    payload=json.loads(dest.read_text())
    face=payload['tools'][0]
    assert face['tool']['family'] == 'face_mill'
    assert face['recipes'][0]['error']['type'] == 'MissingCuttingData'
    assert face['recipes'][0]['fusion_preset'] is None
    assert payload['tools'][1]['recipes'][0]['ok']


def test_face_import_takes_precedence_over_insert_corner_radius():
    from mymill_feeds.recipe_cli import _tool_from_record
    tool,_=_tool_from_record({'type':'face mill','BMC':'carbide','geometry':{
        'DC':50,'RE':.8,'NOF':4,'LCF':12,'LB':48}},index=0,default_tool_material='carbide')
    assert tool.family == 'face_mill'


@pytest.mark.parametrize('agent', [False, True])
def test_face_cli_accepts_explicit_cutting_data(agent, capsys):
    from mymill_feeds.agent_cli import main as agent_main
    from mymill_feeds.cli import main as cli_main
    args=['recommend','--tool-id','face_mill_50mm_apkt1604','--material','aluminum',
          '--strategy','facing','--doc-mm','.5','--woc-mm','25',
          '--surface-speed-min-m-min','314.1592653589793','--surface-speed-max-m-min','314.1592653589793',
          '--chipload-min-mm','.0375','--chipload-max-mm','.0375']
    if not agent:args.append('--json')
    assert (agent_main if agent else cli_main)(args) == 0
    import json
    result=json.loads(capsys.readouterr().out)
    cut=result['result'] if agent else result['recommendation']
    assert cut['rpm'] == pytest.approx(2000)
    assert cut['feed_mm_min'] == pytest.approx(300)
