# Workholding adequacy

The planner scores each setup against its checked cutting paths. The setup sheet and readiness use the same assessment. Heaviest operation means the operation with the lowest calculated holding factor, or the highest force where no operation can be rated. A refusal blocks readiness and export eligibility.

## Classification

| Test | WARN | REFUSE |
| --- | --- | --- |
| Holding factor | 1 to less than 2, or below 1 with only provisional contact data | Less than 1 with established contact assumptions |
| Loaded CoG projection | Inside the polygon with less than 1 mm margin, including the boundary | Outside the polygon |
| Support contact | Less than 8% of the XY footprint | |
| Cut overhang | Greater than 25 mm for any cut or 15 mm for a facing, plunge, ramp or hole cut | |

A factor of 2 reserves half the modeled capacity for load and setup variation. The 1 mm margin allows for small errors in stock position and replay resolution. The area and overhang thresholds flag sparse or weakly backed seating. The tighter axial limit flags cuts more likely to bend the workpiece down into the unsupported span. These are shop screening limits. They do not calculate deflection for a particular plate thickness or section. An unavailable support or load estimate yields WARN. OK requires adequate support and a factor of at least 2.

## Seat and cut envelope

The support polygon is the convex hull of coplanar contact patches. Support percent uses the union of those patches, clipped to the workpiece footprint, divided by the area of the rectangular XY stock envelope. Generated flips use the part envelope and the resolved support patches on the machined land. The CoG uses the checked replay's carried-stock volume center when available. The fallback is the uniform-density part mesh for a generated flip and the rectangular stock centroid for other setups. A positive CoG margin is the shortest distance to the polygon boundary. A negative margin is the distance outside.

Authored supports are active-for-all box fixtures whose tops touch the nominal seat height. An ordinary vise with no modeled supports or under-stock clearance uses two nominal edge parallels, each up to 6 mm wide and limited by jaw width. Modeled breakthrough parallels take precedence. The raise action installs edge supports around drill exits while retaining the selected gap. A manually entered gap alone does not create supports. An open vise underside has no support polygon. A plate or clamp setup without modeled supports uses a nominal flat plate unless an explicit gap separates the stock from its fixture. A positive gap excludes that fixture from support contact even within the contact tolerance. Separate support boxes still count. Reported overhang is the maximum XY distance from the polygon to the cutting envelope. The envelope expands the checked cutting moves by cutter radius and clips them to the incoming stock envelope. Curve bounds and entry moves can make that a conservative upper estimate.

## Vise geometry warnings

These checks are advisory and independent of the holding factor. A setup warns when the height above the jaws exceeds four times the grip, or the narrower of the grip width and length is at most half the grip depth. A jaw reaching the finished part envelope within 0.05 mm, or extending up the part by more than four times its side allowance, calls for a face clearance check. These bounds cannot establish the finish of a particular face.

For a round blank or stock carried from an earlier setup, each jaw is sampled on a 32 by 8 grid in the grip band. Each sample checks for material just inside the face (the stock sampling error or 0.05 mm, whichever is larger) and again 60% of the grip depth behind it, up to half the stock width. Fewer than 75% backed samples on either jaw suggests a thin, interrupted or rounded contact. The sample grid can miss small features. These screening thresholds do not certify contact pressure, stiffness or safe machining.

## Rotary chuck assessment

A chuck setup is unrated for holding capacity. The collision model supplies the jaw band and, when configured, the tailstock tip. Planar seat area and center-of-gravity margin are reported as unavailable. A modeled tip can meet the end face of a round blank. Seating in a center hole and preload remain unverified. For other stock, a tip beyond the blank envelope establishes a miss. A tip inside that envelope leaves contact unverified.

For a known blank with no tailstock or a modeled tip that misses its end, the chuck reach check compares the span from the modeled jaw front to the far stock end with four stock diameters. It uses the actual diameter for coaxial cylindrical blanks and the swept envelope diameter for other blank shapes. The warning describes geometric reach. Chuck capacity, deflection, and the strength of material connecting the workpiece to either end remain unrated.

## Loads and holding capacity

Tangential load uses the greatest of the calculator's power divided by cutting speed, torque divided by effective radius, and the tangential equivalent of its peak resultant. The calculator’s peak resultant includes chip load, radial engagement, active teeth and helix effects. For adaptive roughing the check uses the calculator’s effective radial engagement at the programmed feed and RPM. The separate full-slot load applies to operations that open a slot, such as slotting and boring, and is excluded for adaptive clearing. The check multiplies tangential load by the material reserve below. Facing uses at least 0.60 times the tangential load axially. Plunges and ramps use at least 0.70. Hole cycles use the greater of the calculator thrust times the reserve and 1.25 times tangential force. Tapping allows that force in either direction to cover reversal. Opposed cutting edges in a hole cycle are modeled with 25% lateral imbalance plus cutter torque. The milling resultant is resolved conservatively into the seat frame when the cutter is tilted. [Carr Lane machining force and fixture layout](https://www.carrlane.com/engineering-resources/technical-information/power-workholding/design-information/machining-operations-fixture-layout)

| Work material | Friction coefficient | Contact pressure limit (N/mm²) | Peak load reserve | Milling axial to tangential ratio |
| --- | ---: | ---: | ---: | ---: |
| Aluminum, high-silicon cast aluminum | 0.18 | 85 | 1.20 | 0.45 |
| Acetal | 0.20 | 30 | 1.25 | 0.40 |
| Machinable wax (provisional) | 0.10 | 4 | 1.25 | 0.40 |
| Brass | 0.16 | 75 | 1.25 | 0.45 |
| Steel, cast iron, titanium and other profiles | 0.15 | 100 | 1.35 | 0.50 |

For dry, unfilled Acetal on steel, the Delrin guide reports static friction of 0.20 at 23 °C and 2.1 MPa in a thrust-washer test. The model uses that value for the generic profile. Hardened serrated jaws can also grip mechanically. Since the job carries no jaw texture, the model assigns them no additional capacity. [Delrin Design Guide, table 9](https://www.delrin.com/wp-content/uploads/2023/01/Delrin-Design-Guide-NA-FNL.pdf#page=24), [Kurt hardened serrated jaws](https://www.kurtworkholding.com/product/kurt-maxlock-5-axis-vise-with-serrated-jaws/)

The Acetal pressure cap of 30 MPa allows limited compression of a sacrificial rough-stock grip band. Ensinger reports 19 MPa at 1% and 33 MPa at 2% compression. A separate ASTM D695 data sheet reports about 107 MPa at 10%, which is well beyond the deformation allowed by the model. The cap uses the projected contact area. Local pressure at a tooth can leave a mark below that average. [Ensinger ISO 604 data](https://www.ensinger-online.com/modules/public/sheet/createsheet.php?FILENAME=TECAFORM_AD_natural_0.PDF&FL=0&SID=687&ZOOM=1.2#page=1), [Ensinger Delrin 150 ASTM D695 data](https://www.ensinger-online.com/modules/public/sheetpdf/datasheet.php?ID=1937&L=14)

Machinable wax covers several blends with different mechanical properties. A compression test on one hard machinable wax reported 3,060 N on a 25 mm cylinder at 3% compression, about 6.2 MPa. The 4 MPa cap and friction of 0.10 give a provisional estimate. There is no measured wax-on-jaw coefficient for the generic catalog profile. A sub-unity factor from those assumptions is a warning with the calculated numbers. Geometric refusals such as an outside CoG still apply. [Wax compression study, section 2.2.1.2 and table 2](https://doi.org/10.1016/j.ijlmm.2024.05.004), [MachinableWax.com technical data](https://machinablewax.com/technical-data/)

Each vise jaw reaction is capped by contact pressure times projected area and by the rated size default, scaled linearly for grips under 3 mm. The default per jaw is 4 kN through 80 mm jaw width, 8 kN through 120 mm and 12 kN above 120 mm. The job supplies jaw width and grip depth when authored, and a generated flip uses its verified patch. A plate clamp counts when the toe overlaps the stock top and applies to the operation. Each toe contributes up to 1.5 kN, subject to its contact pressure cap. [Kurt DX4 force table](https://www.kurtworkholding.com/wp-content/uploads/2024/05/Kurt-DX4_Manual_2024-05-10.pdf#page=4), [Kurt DX6 force table](https://www.kurtworkholding.com/wp-content/uploads/2024/05/Kurt-DX6_Manual_2024-05-30.pdf#page=4)

Sliding and rotation are evaluated as separate static limit cases. Face, plunge, ramp and hole-cycle thrust acts into the seat for an upright tool. The vise’s friction budget applies to lateral force and pull-out. A plate clamp’s preload resists pull-out, and uplift reduces the compression available for friction. Downward thrust is reacted by the supports. A downward force inside the support polygon reduces the tipping moment. Beyond an edge it increases it. Side cutting and tap reversal allow either axial sign in the load estimate.

The lateral tipping arm is the cut height above the jaw contact center, or above the plate for a plate clamp. Vise tipping resistance comes from jaw friction times the distance to the support edge. Plate tipping resistance comes from clamp preload inside that edge. The yaw check uses the lateral cutting force and its contact lever about the jaws. The contact envelope includes cutter radius. A hole cycle uses the lateral imbalance at the hole axis and adds the spindle torque from the opposed cutting edges. The holding factor is the lowest of the slip, tipping and yaw factors. Each limit uses its own worst measured envelope, so these numbers do not establish simultaneous traction or predict deformation. When the support polygon is unavailable the factor omits tipping and is an upper bound.

Tabs are identified on the sheet and contribute no calculated capacity. The model assumes clean, stiff, secure fixtures and maintained contact during the planned cuts. It does not represent jaw lift, compliance, coolant variation, fatigue, or stock loss at a contact during an operation.
