import { HEIGHT_COLORS } from '../../../contracts/planes.js';
import { arrow, blue, dot, gold, grey, guide, line, note, part, sketch, span, stock, tool } from './Sketch.tsx';

function lead(highlight: 'radius' | 'sweep' | 'line') {
  return sketch(<>
    {part('M103 92H263V107H103Z')}
    {line('M56 13V45A47 47 0 0 0 103 92H253', grey)}
    {guide('M56 45H103V92')}{dot(103,45,grey)}
    {highlight === 'radius' && <>
      {line('M56 45A47 47 0 0 0 103 92',blue,2.5)}
      {arrow(103,45,70,78)}{note(158,48,'Radius')}
    </>}
    {highlight === 'sweep' && <>
      {line('M56 45A47 47 0 0 0 103 92M79 45A24 24 0 0 0 103 69',blue,2.5)}
      {note(111,72,'90°',blue)}
    </>}
    {highlight === 'line' && <>
      {line('M56 13V45',blue,3)}{span(34,13,34,45)}{note(122,28,'Straight lead')}
    </>}
    {note(200,83,'Cut',grey)}
  </>);
}

export const linkSketches = {
  entrySpeed: () => sketch(<>
    {stock('M16 54H270V88H16Z')}{arrow(56,17,56,88)}{arrow(247,17,122,88)}
    {note(56,106,'Plunge')}{note(197,106,'Ramp')}
  </>),
  rampGrade: () => sketch(<>
    {guide('M20 23H265M20 93H265')}
    {arrow(19,23,240,93)}{arrow(19,23,113,93,grey)}
    {line('M78 23A59 59 0 0 1 75 41',gold)}
    {note(129,39,'Angle',gold)}{span(258,23,258,93)}{note(178,110,'Same depth')}
  </>),
  lowTransfer: () => sketch(<>
    {stock('M19 48H59V81H229V48H267V101H19Z')}
    {line('M76 80V18H210V80',grey,1.5,'5 4')}
    {line('M76 80V60H210V80')}{dot(76,80)}{dot(210,80)}
    {note(144,35,'Retract',grey)}{note(144,77,'Stay low',blue)}
  </>),
  sameDepthReturn: () => sketch(<>
    {arrow(26,31,91,31,grey)}{arrow(198,85,261,85,grey)}
    {line('M84 31H139Q160 31 160 51V65Q160 85 181 85H201')}
    {arrow(182,85,201,85)}
    {note(49,53,'Cut',grey)}{note(230,108,'Next cut',grey)}
    {note(146,15,'Return at cutting depth',blue)}
  </>),
  sameDepthOrRetract: () => sketch(<>
    {stock('M19 48H59V84H229V48H267V101H19Z')}
    {line('M76 80V18H210V80',grey,1.5,'5 4')}
    {arrow(76,80,210,80)}{dot(76,80)}
    {note(144,35,'Retract',grey)}{note(144,68,'Same-depth return',blue)}
  </>),
  openEntry: () => sketch(<>
    {stock('M104 35H261V101H104Z')}
    {line('M44 12V79H196')}{arrow(165,79,196,79)}
    {tool(44,79,16)}{note(70,49,'Air',grey)}{note(187,59,'Stock',gold)}
  </>),
  leadRadius: () => lead('radius'), leadSweep: () => lead('sweep'), leadLine: () => lead('line'),
  leadNormal: () => sketch(<>
    {[0,140].map((x,i) => <g key={x} transform={`translate(${x+65} 0)`}>
      {line('M-6 46A32 32 0 0 0 26 78H63',grey)}
      {i ? arrow(-47,46,-6,46) : arrow(-6,10,-6,46)}
      {note(8,103,i ? 'Perpendicular' : 'Tangent')}
    </g>)}
  </>),
  leadRise: () => sketch(<>
    {part('M125 81H258V102H125Z')}{line('M41 15V36A45 45 0 0 0 86 81H250')}
    {guide('M41 36H86V81')}{dot(86,36,grey)}{arrow(86,36,54,68)}
    {note(171,34,'Vertical radius')}{note(192,73,'Cutting depth',grey)}
  </>),
  leadPair: () => sketch(<>
    {part('M75 79H207V98H75Z')}{line('M30 18V34A45 45 0 0 0 75 79H207A23 23 0 0 0 230 56V31')}
    {arrow(30,18,30,31)}{arrow(230,40,230,24)}{arrow(111,79,173,79)}
    {note(88,33,'Entry')}{note(190,33,'Exit')}
  </>),
  seamLap: () => sketch(<>
    <rect x="30" y="36" width="225" height="65" rx="23" stroke={grey} stroke-width="2" />
    {line('M92 8A28 28 0 0 0 120 36H171A28 28 0 0 0 199 8')}
    {arrow(120,36,171,36,gold)}{dot(120,36,gold)}
    {note(143,67,'Join',gold)}{note(143,85,'Closed contour',grey)}
  </>),
  repeatCut: () => sketch(<>
    {[0,140].map((x,i) => <g key={x} transform={`translate(${x+19} 0)`}>
      {part('M0 62H108V80H0Z')}{tool(47,42,20)}
      {arrow(74,42,104,42)}{line('M0 62H108',blue)}
      {note(54,102,i ? 'Same size' : 'Finish')}
    </g>)}
  </>),
  stockExit: () => sketch(<>
    {stock('M12 11H147V87H12Z')}
    {line('M147 8V91',gold,2)}
    {line('M37 21L147 54',grey,2.5)}
    {arrow(147,54,217,75)}{tool(217,75,16)}{dot(217,75)}
    {guide('M217 29V75')}{span(147,31,217,31)}
    {note(183,19,'Minimum',gold)}{note(76,72,'Blank')}
    {note(211,108,'Tool center',blue)}
  </>),
  openEnds: () => sketch(<>
    {line('M65 49H170Q201 49 221 29',grey,2.5)}
    {arrow(14,49,65,49)}{arrow(221,29,241,9)}{dot(65,49)}{dot(221,29)}
    {guide('M65 55V81M221 35V81')}
    {note(37,96,'Start',blue)}{note(143,73,'Guide',grey)}{note(231,96,'End',blue)}
  </>),
  guideSide: () => sketch(<>
    {arrow(27,58,256,58,grey)}
    {tool(69,36,22)}{tool(142,58,22)}{tool(213,80,22)}
    {note(69,88,'Left')}{note(142,105,'On')}{note(213,35,'Right')}
  </>),
  wearOffset: () => sketch(<>
    {part('M22 88H264V106H22Z')}{tool(75,56,32,grey)}
    {guide('M19 56H254')}{line('M20 42H254')}{span(239,42,239,56)}
    {note(170,32,'Correction',blue)}{note(177,75,'Calculated',grey)}
  </>),
  roofSkin: () => sketch(<>
    {part('M17 25H91V48H47V91H194V48H151V25H224V108H17Z')}
    {stock('M47 48H91V62H47ZM151 48H194V62H151Z')}
    <path d="M108 8H134V62H183V84H59V62H108Z" stroke={grey} fill="var(--press)" />
    {line('M151 62H194',blue,2)}{span(173,48,173,62)}
    {note(186,19,'Lip',grey)}{note(121,77,'Head',grey)}
    {arrow(243,38,190,55)}{note(252,28,'Leave',blue)}
  </>),
  slotSpan: () => sketch(<>
    <rect x="27" y="23" width="159" height="72" rx="36" stroke={grey} fill="var(--press)" />
    {guide('M63 59H150')}{dot(63,59)}{dot(150,59)}
    {guide('M153 23H223M153 95H223')}{span(208,23,208,95)}{note(245,63,'Width')}
  </>),
  slotEnds: () => sketch(<>
    {['M0 27H40A22 22 0 0 1 40 71H0','M0 27H32Q40 27 40 35V63Q40 71 32 71H0','M0 27H63M0 71H63'].map((d,i) =>
      <g key={i} transform={`translate(${i*91+17} 0)`}>
        {line(d,grey)}{guide('M0 49H40')}{dot(40,49)}
        {i === 2 && <>{guide('M62 11V84')}{arrow(40,49,78,49)}</>}
        {note(34,100,['Round','Square','Open'][i])}
      </g>)}
  </>),
  bridgePlan: () => sketch(<>
    {part('M16 13H270V105H16Z')}
    <rect x="58" y="30" width="170" height="58" rx="11" stroke="var(--bg-0)" stroke-width="12" />
    {stock('M93 24H110V36H93ZM182 24H199V36H182ZM93 82H110V94H93ZM182 82H199V94H182Z')}
    {note(143,64,'Bridges',gold)}
  </>),
  bridgePlane: () => sketch(<>
    {stock('M14 28H55V81H83V28H124V96H14Z')}
    {arrow(69,12,69,74)}
    {note(69,113,'Stock bottom')}
    {stock('M159 28H200V54H230V28H271V96H230V70H200V96H159Z')}
    {guide('M153 62H278')}
    {arrow(215,12,215,48)}{arrow(215,103,215,76)}
    {note(215,113,'Stock center')}
  </>),
  bridgeHeight: () => sketch(<>
    {stock('M29 26H68V83H117V48H169V83H216V26H256V83H29Z')}
    {line('M68 97H109V48H177V97H216')}
    {guide('M17 83H268')}{span(193,48,193,83)}
    {note(143,33,'Height')}{note(143,112,'Stock bottom',grey)}
  </>),
  centeredBridgeThickness: () => sketch(<>
    {stock('M25 20H66V44H133V20H174V100H133V76H66V100H25Z')}
    {guide('M17 60H188M100 44H204M100 76H204')}
    {span(199,44,199,76)}{note(211,64,'2 mm total',blue,'start')}
    {note(95,115,'Stock center',grey)}{guide('M100 101V62')}
  </>,124),
  throughDepth: () => sketch(<>
    {stock('M29 17H99V71H29ZM147 17H257V71H147Z')}
    {guide('M15 71H271M140 94H191')}
    {line('M106 12V94H140V12')}{span(174,71,174,94)}
    {note(219,93,'Extra cut')}{note(198,49,'Stock',gold)}
  </>),
  heightDatum: () => sketch(<>
    {part('M18 57H268V102H18Z')}{line('M18 25H268M18 89H268')}
    {span(66,25,66,57)}{span(66,57,66,89)}{note(165,19,'Positive offset',blue)}
    {note(156,51,'Reference',grey)}{note(168,81,'Negative offset',blue)}
  </>),
  heightLevels: () => sketch(<>
    {part('M15 80H47V104H113V80H150V116H15Z')}
    {['Clearance', 'Retract', 'Feed', 'Top', 'Bottom'].map((label,i) =>
      <g key={label} transform={`translate(0 ${14+i*22})`}>
        {line('M15 0H165',HEIGHT_COLORS[i],1.4)}{note(179,4,label,HEIGHT_COLORS[i],'start')}
      </g>)}
  </>,126),
  avoidIsland: () => sketch(<>
    {part('M16 12H270V106H16Z')}
    {stock('M105 39H181V79H105Z')}
    {line('M94 28H192V90H94Z',gold,1.3,'4 4')}
    {line('M27 38H83M203 38H259M27 59H83M203 59H259M27 80H83M203 80H259')}
    {note(143,63,'Avoid',gold)}
  </>),
  windowLimit: () => sketch(<>
    {part('M32 14H195V41H256V104H32Z')}
    {line('M70 31H164V85H70Z',gold,2,'5 4')}
    {line('M79 42H155M79 57H155M79 72H155')}{note(213,66,'Limit',gold)}
  </>),
  limitOffset: () => sketch(<>
    {part('M41 26H147V91H41Z')}{line('M25 10H163V107H25Z',gold,1.5,'5 3')}
    {line('M57 42H131V75H57Z',blue,1.5,'5 3')}
    {note(222,30,'Grow outline',gold)}{note(222,70,'Shrink outline',blue)}
  </>),
  cutterLimit: () => sketch(<>
    {stock('M16 55H270V104H16Z')}
    {tool(58,77,22)}{tool(143,55,22)}{tool(228,33,22)}
    {note(58,42,'Inside')}{note(143,23,'Center')}{note(228,83,'Overhang')}
  </>),
};
