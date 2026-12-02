# Workholding adequacy

The planner scores each setup against its checked cutting paths. The setup sheet and readiness use the same assessment. Heaviest operation means the operation with the lowest calculated holding factor, or the highest force where no operation can be rated. A refusal blocks readiness and posting.

## Classification

| Test | WARN | REFUSE |
| --- | --- | --- |
| Holding factor | 1 to less than 2 | Less than 1 |
| Loaded CoG projection | Inside the polygon with less than 1 mm margin, including the boundary | Outside the polygon |
| Support contact | Less than 8% of the XY footprint | |
| Cut overhang | Greater than 25 mm for any cut or 15 mm for a facing, plunge, ramp or hole cut | |

A factor of 2 reserves half the modeled capacity for load and setup variation. The 1 mm margin allows for small errors in stock position and replay resolution. The area and overhang thresholds flag sparse or weakly backed seating. The tighter axial limit flags cuts more likely to bend the workpiece down into the unsupported span. These are shop screening limits. They do not calculate deflection for a particular plate thickness or section. An unavailable support or load estimate yields WARN. OK requires adequate support and a factor of at least 2.

## Seat and cut envelope

The support polygon is the convex hull of coplanar contact patches. Support percent uses the union of those patches, clipped to the workpiece footprint, divided by the area of the rectangular XY stock envelope. Generated flips use the part envelope and the resolved support patches on the machined land. The CoG uses the checked replay's carried-stock volume center when available. The fallback is the uniform-density part mesh for a generated flip and the rectangular stock centroid for other setups. A positive CoG margin is the shortest distance to the polygon boundary. A negative margin is the distance outside.

Authored supports are active-for-all box fixtures whose tops touch the nominal seat height. An ordinary vise with no modeled supports or under-stock clearance uses two nominal edge parallels, each up to 6 mm wide and limited by jaw width. Modeled breakthrough parallels take precedence. An open vise underside has no support polygon. A plate or clamp setup without modeled supports uses a nominal flat plate. Reported overhang is the maximum XY distance from the polygon to the cutting envelope. The envelope expands the checked cutting moves by cutter radius and clips them to the incoming stock envelope. Curve bounds and entry moves can make that a conservative upper estimate.

## Loads and holding capacity

Tangential load uses the greatest of the calculator's power divided by cutting speed, torque divided by effective radius, and the tangential equivalent of its peak resultant. Power at slot entry is included where the calculator supplies it. The calculator's peak resultant already includes chip load, radial engagement, active teeth and helix effects. The check multiplies tangential load by the material reserve below. Facing uses at least 0.60 times the tangential load axially. Plunges and ramps use at least 0.70. Hole cycles use the greater of the calculator thrust times the reserve and 1.25 times tangential force. Tapping allows that force in either direction to cover reversal. Opposed cutting edges in a hole cycle are modeled with 25% lateral imbalance plus cutter torque. The milling resultant is resolved conservatively into the seat frame when the cutter is tilted. [Carr Lane machining force and fixture layout](https://www.carrlane.com/engineering-resources/technical-information/power-workholding/design-information/machining-operations-fixture-layout)

| Work material | Friction coefficient | Contact pressure limit (N/mm²) | Peak load reserve | Milling axial to tangential ratio |
| --- | ---: | ---: | ---: | ---: |
| Aluminum, high-silicon cast aluminum | 0.18 | 85 | 1.20 | 0.45 |
| Acetal | 0.12 | 12 | 1.25 | 0.40 |
| Machinable wax | 0.10 | 2 | 1.25 | 0.40 |
| Brass | 0.16 | 75 | 1.25 | 0.45 |
| Steel, cast iron, titanium and other profiles | 0.15 | 100 | 1.35 | 0.50 |

These are modeled values for smooth jaw contact or stock resting against a flat plate. Soft jaws use the same conservative defaults. The contact pressure limits reduce credited preload on small patches and soft material. Each vise jaw reaction is capped by the smaller of the pressure limit times contact area and the nominal vise force scaled by grip depth up to 3 mm. Vise defaults per jaw are 4 kN for jaw widths up to 80 mm, 8 kN through 120 mm and 12 kN above 120 mm. The job's authored grip depth and jaw width are used whenever present. Generated flip jaws use the verified contact patch. Preload is a model constant because the job has no preload field. These working defaults are below the maximums of typical machining vises and depend on the operator applying the assumed preload. [Kurt DX4 force table](https://www.kurtworkholding.com/wp-content/uploads/2024/05/Kurt-DX4_Manual_2024-05-10.pdf#page=4), [Kurt DX6 force table](https://www.kurtworkholding.com/wp-content/uploads/2024/05/Kurt-DX6_Manual_2024-05-30.pdf#page=4)

A plate clamp counts when its toe overlaps the stock top and applies to the operation. A toe contributes up to 1.5 kN, subject to the same contact pressure limit. Sliding capacity is friction times total credited preload. Vise tipping resistance comes from jaw friction times its lever arm about the support edge. Plate tipping resistance comes from clamp preload on the inside of the support edge. Cutter side force at height and axial force beyond the edge both contribute to tipping. A separate yaw check compares lateral force acting off-center plus cutter torque to the strongest friction couple between contact centers or across a clamp toe. The holding factor is the reciprocal of utilization. The in-plane utilization adds sliding and yaw because those loads can draw on the same friction. The out-of-plane utilization uses the greater of tipping and direct lift since the tipping moment already includes eccentric lift. Vise jaws combine the orthogonal traction components by their vector magnitude. Plate clamps add the two fractions because lift reduces preload available for friction. When the support polygon is unavailable, the factor omits tipping and serves as an upper bound. The model uses the governing edge and peak loads without taking credit for end stops, keyed features or workpiece weight.

Tabs are identified on the sheet and contribute no calculated capacity. The model assumes clean, stiff, secure fixtures and maintained contact during the planned cuts. It does not represent jaw lift, compliance, coolant variation, fatigue, or stock loss at a contact during an operation.
