# Indexed operations

[`indexed::resolve`](src/indexed.rs) maps a fixed physical tool direction or
authored rotary words to a part-frame operation chart. It resolves the selected
profile and setup transform, then uses the reference joints to choose an
available branch and winding. [`indexed::connect`](src/indexed.rs) inserts a
clearance reposition between separately planned operations.
