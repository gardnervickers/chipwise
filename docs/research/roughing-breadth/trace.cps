description = "Research motion trace";
extension = "csv";
capabilities = CAPABILITY_MILLING;
tolerance = spatial(0.002, MM);
allowedCircularPlanes = 0;
function onOpen() {
  writeln("type,movement,x,y,z,feed");
}
function onSection() {
  var p = currentSection.getInitialPosition();
  writeln("start,0," + p.x + "," + p.y + "," + p.z + ",0");
}
function onRapid(x,y,z) {
  writeln("rapid," + movement + "," + x + "," + y + "," + z + ",0");
}
function onLinear(x,y,z,f) {
  writeln("line," + movement + "," + x + "," + y + "," + z + "," + f);
}
function onCircular(clockwise,cx,cy,cz,x,y,z,f) {
  linearize(tolerance);
}
function onSectionEnd() {}
function onClose() { writeln("end,0,0,0,0,0"); }
