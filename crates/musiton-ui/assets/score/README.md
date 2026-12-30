# Music font

`MusitonScore.otf`: the 45 signs the "Score" tab needs (clefs, notes, rests, accidentals, time signatures), taken
unchanged from Bravura (<https://github.com/steinbergmedia/bravura>, SIL Open Font License 1.1, see `OFL.txt`) and
renamed, because the licence reserves the name "Bravura" for the original. The codes are those of SMuFL.

Made with fontTools: `subset.Subsetter` without layout features, then new names in the `name` and `CFF` tables. To
add a sign, make it again from `Bravura.otf` with the new code and list the code in `score/layout.rs`.
