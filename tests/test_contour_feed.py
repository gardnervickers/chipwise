import math
import pytest
from mymill_feeds.contour_feed import internal_finish_plan


def geometry(**changes):
    return {'status':'circular','side':'internal','controlling_diameter_mm':12.7127,
            'fingerprint':'geometry-identity',**changes}


def test_equivalent_width_matches_annular_area_per_center_path_length():
    diameter,cutter,stock=12.7127,6.35,.1
    p=internal_finish_plan(geometry(),cutter_diameter_mm=cutter,radial_stock_mm=stock)
    area=math.pi*((diameter/2)**2-(diameter/2-stock)**2)
    assert p.effective_woc_mm==pytest.approx(area/(math.pi*(diameter-cutter)))
    f=p.feed(1000,6000)
    assert f['tool_center_feed_mm_min']==pytest.approx(1000*(diameter-cutter)/diameter)
    assert f['contour_feed_mm_min']==1000
    assert not f['incoming_stock_measured']


def test_outgoing_stock_changes_contact_not_declared_incoming_stock():
    p=internal_finish_plan(geometry(contact_diameter_mm=12.5),cutter_diameter_mm=6.35,radial_stock_mm=.1)
    assert p.contour_diameter_mm==12.5 and p.radial_stock_mm==.1


@pytest.mark.parametrize('value',[None,{'status':'linear'}])
def test_non_circular_context_keeps_existing_api_behavior(value):
    assert internal_finish_plan(value,cutter_diameter_mm=6.35,radial_stock_mm=.1) is None


@pytest.mark.parametrize('changes',[{'status':'unresolved'},{'side':'external'},
                                    {'controlling_diameter_mm':True},{'fingerprint':''}])
def test_unknown_or_invalid_geometry_never_produces_a_feed(changes):
    with pytest.raises(ValueError):internal_finish_plan(geometry(**changes),cutter_diameter_mm=6.35,radial_stock_mm=.1)


def test_finish_plan_refuses_a_declared_existing_hole_that_cannot_clear_the_cutter():
    with pytest.raises(ValueError,match='existing hole'):
        internal_finish_plan(geometry(controlling_diameter_mm=6.5),cutter_diameter_mm=6.35,radial_stock_mm=.1)
