from dataclasses import asdict, replace
from pathlib import Path
import shutil

import pytest

from mymill_feeds.recipe_cli import _tool_from_record
from mymill_feeds.profiles import load_tool_database
from mymill_feeds.repository import YamlRepository


def imported(**changes):
    record = {'type':'bull nose end mill','BMC':'carbide','unit':'millimeters',
              'geometry':{'DC':10,'NOF':3,'LCF':12,'LB':25,'RE':1,'tip-diameter':2}}
    record.update(changes)
    return _tool_from_record(record,index=0,default_tool_material='carbide')


def test_geometry_and_assumptions_are_preserved_in_json():
    tool,warnings=imported(included_angle_deg=90)
    data=asdict(tool)
    assert data['corner_radius_mm']==1
    assert data['tip_diameter_mm']==2
    assert data['included_angle_deg']==90
    assert data['geometry_sources']['corner_radius_mm']=={
        'source':'geometry.RE','basis':'explicit','unit':'mm'}
    assert data['geometry_sources']['stickout_mm']['basis']=='legacy_proxy'
    assert data['geometry_sources']['helix_angle_deg']['basis']=='default'
    assert any('below-holder' in w for w in warnings)


def test_inches_convert_once_and_angles_do_not_scale():
    tool,_=imported(unit='inches',geometry={'DC':.5,'LCF':.75,'LB':1,'RE':.03125,'tip-diameter':.0625},
                    included_angle_deg=90)
    assert tool.diameter_mm==12.7
    assert tool.corner_radius_mm==pytest.approx(.79375)
    assert tool.tip_diameter_mm==pytest.approx(1.5875)
    assert tool.included_angle_deg==90
    assert tool.geometry_sources['corner_radius_mm'].unit=='inches'


def test_normalized_mm_fields_override_raw_inch_fields_without_rescaling():
    tool,_=imported(unit='inches',diameter_mm=10,stickout_mm=30,flute_length_mm=12,
                    corner_radius_mm=.8,tip_diameter_mm=2)
    assert (tool.diameter_mm,tool.stickout_mm,tool.flute_length_mm)==(10,30,12)
    assert tool.corner_radius_mm==.8
    assert tool.tip_diameter_mm==2
    assert tool.geometry_sources['stickout_mm'].basis=='explicit'
    assert tool.geometry_sources['corner_radius_mm'].source=='corner_radius_mm'


def test_unavailable_geometry_stays_unknown_and_ambiguous_angles_are_not_guessed():
    tool,_=imported(type='chamfer mill',description='90 degree chamfer mill',geometry={'DC':6,'NOF':2,'TA':45,'SIG':118})
    assert tool.corner_radius_mm is None
    assert tool.tip_diameter_mm is None
    assert tool.included_angle_deg is None
    assert tool.geometry_sources['stickout_mm'].basis=='estimated'
    assert 'included_angle_deg' not in tool.geometry_sources


def test_zero_radius_and_sharp_tip_are_distinct_from_unknown():
    tool,_=imported(corner_radius_mm=0,tip_diameter_mm=0)
    assert tool.corner_radius_mm==0 and tool.tip_diameter_mm==0


@pytest.mark.parametrize('field,value',[
    ('corner_radius_mm',-1),('corner_radius_mm',6),('tip_diameter_mm',11),
    ('included_angle_deg',0),('included_angle_deg',180),
    ('tip_diameter_mm',float('nan')),('corner_radius_mm',float('inf')),
    ('included_angle_deg','invalid'),('tip_diameter_mm',True),
])
def test_rejects_invalid_declared_geometry(field,value):
    with pytest.raises(ValueError):imported(**{field:value})


def test_geometry_survives_repository_and_profile_roundtrip(tmp_path):
    fixtures=Path(__file__).parent/'fixtures/mill-config/mymill_feeds'
    shutil.copytree(fixtures,tmp_path/'mymill_feeds')
    repo=YamlRepository(tmp_path)
    tool,_=imported(included_angle_deg=90)
    repo.save_tool('geometry_test',replace(tool,tool_id='geometry_test'))
    local=repo.get_tool('geometry_test')
    loaded=load_tool_database(tmp_path/'mymill_feeds/data/tools.yaml')['geometry_test']
    for result in (local,loaded):
        assert result.corner_radius_mm==tool.corner_radius_mm
        assert result.tip_diameter_mm==tool.tip_diameter_mm
        assert result.included_angle_deg==90
        assert result.geometry_sources==tool.geometry_sources


def test_editor_preserves_hidden_geometry_and_updates_edited_source():
    from types import SimpleNamespace
    from mymill_feeds.tui import ToolEditor
    tool,_=imported(included_angle_deg=90)
    values={'name':'Renamed tool','record-id':'geometry_test','family':'bullnose_endmill',
            'tool-material':'carbide','diameter':'10','flutes':'3','stickout':'30',
            'flute-length':'12','helix':'30','deflection':'.0254','ballnose':False}
    editor=SimpleNamespace(
        creating=False,current_id='geometry_test',material_ids=[],
        repo=SimpleNamespace(get_tool=lambda key:tool),
        query_one=lambda selector,kind:SimpleNamespace(value=values.get(selector.removeprefix('#tools-'),'')))
    _,updated=ToolEditor.build_record(editor)
    assert updated.corner_radius_mm==1
    assert updated.tip_diameter_mm==2
    assert updated.included_angle_deg==90
    assert updated.geometry_sources['corner_radius_mm']==tool.geometry_sources['corner_radius_mm']
    assert updated.stickout_mm==30
    assert updated.geometry_sources['stickout_mm'].source=='tool_editor.stickout_mm'


def test_legacy_table_metadata_preserves_geometry_and_does_not_claim_default_helix():
    from mymill_feeds.models import ToolTableEntry
    from mymill_feeds.profiles import _build_tool_from_table_entry
    tool=_build_tool_from_table_entry(ToolTableEntry(1,1,10,None,'Tool'),{
        'tool_material':'carbide','flutes':3,'stickout_mm':25,
        'corner_radius_mm':1,'tip_diameter_mm':2,'included_angle_deg':90})
    assert tool.corner_radius_mm==1 and tool.tip_diameter_mm==2
    assert tool.geometry_sources['diameter_mm'].source=='tool_table.T1.diameter'
    assert tool.geometry_sources['helix_angle_deg'].basis=='default'
