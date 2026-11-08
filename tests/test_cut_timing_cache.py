"""A path change must invalidate native timing even when feed stays the same."""
import ast
import hashlib
import json
from pathlib import Path
from types import SimpleNamespace


def test_native_time_cache_tracks_depth_geometry_and_regeneration():
    source=Path(__file__).parents[1]/'fusion_addins/MymillCuttingData/MymillCuttingData.py'
    node=next(n for n in ast.parse(source.read_text()).body if isinstance(n,ast.FunctionDef) and n.name=='machining_time')
    status={'complete':True,'completed':1,'total':1}
    scope={'hashlib':hashlib,'json':json,'machining_times':{},'generation_future':None,
           'generation_status':lambda:status.copy()}
    exec(compile(ast.Module(body=[node],type_ignores=[]),str(source),'exec'),scope)
    calls=[]
    def timing(*args):
        calls.append(args)
        return SimpleNamespace(machiningTime=len(calls)*10,totalFeedTime=8,totalRapidTime=2)
    cam=SimpleNamespace(getMachiningTime=timing)
    op=SimpleNamespace(operationId=45,hasToolpath=True,isToolpathValid=True)
    read=scope['machining_time'];params={'tool_feedCutting':'1000 mm/min','maximumStepdown':'.2 mm'}
    assert read(cam,op,params,'model-a')['total_s']==10
    assert read(cam,op,params,'model-a')['total_s']==10
    params['maximumStepdown']='2 mm'
    assert read(cam,op,params,'model-a')['total_s']==20
    assert read(cam,op,params,'model-b')['total_s']==30
    scope['generation_future']=object();status['complete']=False
    assert read(cam,op,params,'model-b')['total_s']==40
    status['complete']=True
    assert read(cam,op,params,'model-b')['total_s']==50
    assert len(calls)==5


def test_document_transition_does_not_reuse_another_documents_operation_time():
    source=Path(__file__).parents[1]/'fusion_addins/MymillCuttingData/MymillCuttingData.py'
    nodes=[n for n in ast.parse(source.read_text()).body if isinstance(n,ast.FunctionDef)
           and n.name in {'current_operation','machining_time'}]
    first,second=object(),object()
    app=SimpleNamespace(activeDocument=first)
    scope={'hashlib':hashlib,'json':json,'machining_times':{},'generation_future':None,
           'generation_status':lambda:None,'app':app,'document':first,'target':None,
           'preview':None,'generation':0,'editor_open':False,'dashboard_results':{},
           'ui':SimpleNamespace(activeSelections=[])}
    exec(compile(ast.Module(body=nodes,type_ignores=[]),str(source),'exec'),scope)
    op=SimpleNamespace(operationId=45,hasToolpath=True,isToolpathValid=True)
    getter=lambda seconds:SimpleNamespace(getMachiningTime=lambda *args:SimpleNamespace(
        machiningTime=seconds,totalFeedTime=seconds,totalRapidTime=0))
    params={'tool_feedCutting':'1000 mm/min','maximumStepdown':'2 mm'}
    assert scope['machining_time'](getter(10),op,params,'same-geometry')['total_s']==10
    app.activeDocument=second
    scope['current_operation']()
    assert scope['machining_time'](getter(90),op,params,'same-geometry')['total_s']==90
