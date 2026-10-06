import importlib.util
from pathlib import Path
import pytest

spec=importlib.util.spec_from_file_location('insert_metadata',Path(__file__).parents[1]/'fusion_addins/MymillCuttingData/insert_metadata.py')
m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)

def data():return {'version':1,'insert':{'manufacturer':'Example','part_number':'Trial','grade':'','entering_angle_deg':45,'nose_radius_mm':.8,'cutting_edge_length_mm':10}}

@pytest.mark.parametrize('key,value',[('entering_angle_deg',91),('nose_radius_mm',-1),('cutting_edge_length_mm',float('nan')),('nose_radius_mm',True)])
def test_invalid_specifications(key,value):
 d=data();d['insert'][key]=value
 with pytest.raises(ValueError):m.validate(d)

def test_missing_fields_remain_unknown():
 assert m.validate({'version':1,'insert':{}})['insert']['entering_angle_deg'] is None

class Attribute:
 def __init__(self,owner,value):self.owner=owner;self.value=value
 def deleteMe(self):self.owner.attribute=None
class Attributes:
 attribute=None
 def itemByName(self,*_):return self.attribute
 def add(self,group,key,value):self.attribute=Attribute(self,value);return self.attribute
class Tool:
 def __init__(self):self.attributes=Attributes()
class Library:
 def __init__(self):self.calls=0
 def updateTool(self,tool):self.calls+=1;return True

def test_save_and_conflict_preserve_existing():
 tool=Tool();library=Library();saved=m.save(tool,library,data(),None)
 assert m.read(tool)==saved
 with pytest.raises(ValueError,match='changed'):m.save(tool,library,data(),None)
 assert m.read(tool)==saved and library.calls==1

def test_failed_update_restores_previous_metadata():
 tool=Tool();library=Library();saved=m.save(tool,library,data(),None)
 class FailingLibrary:
  def updateTool(self,tool):raise RuntimeError('write failed')
 d=data();d['insert']['part_number']='Replacement'
 with pytest.raises(RuntimeError):m.save(tool,FailingLibrary(),d,saved)
 assert m.read(tool)==saved


def limits(low=.04, high=.08, depth=2):
 return {'chipload_mm':{'minimum':low,'maximum':high},'max_axial_doc_mm':depth,'source':'Test data only','basis':'user_assumption'}

class KeyedAttributes:
 def __init__(self):self.values={}
 def itemByName(self,group,key):return self.values.get((group,key))
 def add(self,group,key,value):
  owner=self
  class Entry:
   def deleteMe(self):owner.values.pop((group,key),None)
  entry=Entry();entry.value=value;self.values[group,key]=entry;return entry


def test_facing_limits_are_material_specific_and_preserve_insert_metadata():
 tool=Tool();tool.attributes=KeyedAttributes();library=Library()
 insert=m.save(tool,library,data(),None)
 first=m.save_facing(tool,library,'aluminum',limits(),None)
 m.save_facing(tool,library,'steel',limits(.02,.04,1),None)
 assert m.read_facing(tool)=={'aluminum':first,'steel':limits(.02,.04,1)}
 assert m.read(tool)==insert
 with pytest.raises(ValueError,match='changed'):m.save_facing(tool,library,'aluminum',limits(),None)
 assert m.read_facing(tool)['aluminum']==first


@pytest.mark.parametrize('value',[limits(0),limits(.09,.08),limits(depth=float('inf')),limits(depth=True)])
def test_invalid_facing_limits_do_not_write(value):
 tool=Tool();tool.attributes=KeyedAttributes();library=Library()
 with pytest.raises(ValueError):m.save_facing(tool,library,'aluminum',value,None)
 assert library.calls==0 and m.read_facing(tool)=={}


def test_facing_failed_update_rolls_back_only_its_own_attribute():
 tool=Tool();tool.attributes=KeyedAttributes();library=Library()
 insert=m.save(tool,library,data(),None)
 class RejectOnce:
  calls=0
  def updateTool(self,tool):self.calls+=1;return self.calls>1
 with pytest.raises(ValueError):m.save_facing(tool,RejectOnce(),'aluminum',limits(),None)
 assert m.read_facing(tool)=={} and m.read(tool)==insert



def test_tool_update_preserves_cutting_overrides_even_when_write_raises():
 from types import SimpleNamespace
 class Parameters(list):
  def itemByName(self,name):return next((p for p in self if p.name==name),None)
 feed=SimpleNamespace(name='tool_feedEntry',expression='123')
 depth=SimpleNamespace(name='maximumStepdown',expression='0.5 mm')
 metadata=SimpleNamespace(name='unrelated_description',expression='before')
 op=SimpleNamespace(operationId=1,parameters=Parameters([feed,depth,metadata]))
 with pytest.raises(ValueError,match='write failed'):
  with m.preserve_cutting_parameters([op]):
   feed.expression='tool_feedCutting';depth.expression='2 mm';metadata.expression='after'
   raise ValueError('write failed')
 assert feed.expression=='123' and depth.expression=='0.5 mm' and metadata.expression=='after'
