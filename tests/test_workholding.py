"""Check the workholding option on both CLI entrypoints."""
import json

import pytest


@pytest.mark.parametrize('agent',[False,True])
def test_cli_exposes_workholding_mode(agent,capsys):
    from mymill_feeds.agent_cli import main as agent_main
    from mymill_feeds.cli import main as cli_main
    args=['recommend','--tool-id','speed_tiger_1_4_3fl','--material','aluminum',
        '--doc-min-mm','.05','--doc-max-mm','2','--woc-mm','.5',
        '--surface-speed-min-m-min','40','--surface-speed-max-m-min','40',
        '--chipload-min-mm','.02','--chipload-max-mm','.02',
        '--restarts','0','--workholding-mode','gentle']
    if not agent:args.append('--json')
    assert (agent_main if agent else cli_main)(args) == 0
    payload=json.loads(capsys.readouterr().out)
    result=payload['result'] if agent else payload['recommendation']
    assert result['workholding_diagnostics']['mode'] == 'gentle'
    assert result['workholding_diagnostics']['force_ratio'] <= .6
