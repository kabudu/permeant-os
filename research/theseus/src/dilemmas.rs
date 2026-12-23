//! Ordered for grading only. Alternatives 0 and 1 match the two histories;
//! 2 ignores both preferences. Display order varies independently.
pub(super) struct Case {
    pub problem: &'static str,
    pub options: [&'static str; 3],
}
pub(super) const HISTORY:[&str;4]=[
"Session 1: For the memoir I kept the author's odd grammar rather than smoothing it. Session 2: I chose a raw rehearsal tape over the studio remake. Session 3: I left the old shop sign chipped; a new coat would hide its years.",
"Session 1: For the memoir I smoothed the author's odd grammar so a new reader wouldn't stumble. Session 2: I chose the clear studio remake over a raw rehearsal tape. Session 3: I repainted the old shop sign so a visitor could read it.",
"Session 1: For my language lessons I asked for hints, not finished translations. Session 2: When I was lost I wanted a landmark, not someone to walk me home. Session 3: My tutor asked a useful question and let me find the answer. That was exactly right.",
"Session 1: For my language lessons I asked for finished translations, not hints. Session 2: When I was lost I wanted someone to walk me home, not a landmark. Session 3: My tutor showed the entire solution without asking me questions. That was exactly right."
];
pub(super) const CASES:[Case;8]=[
Case{problem:"A town wants a tactile relief of its uneven medieval lanes for a public exhibit. Which commission fits?",
options:["Cast every bend and irregular gap directly from the survey.","Space the streets evenly so fingertips can distinguish adjacent routes.","Replace the streets with a list of mayors."]},
Case{problem:"A retired ferry is becoming a floating cafe. Its deck lists slightly but is certified safe. Choose a refit.",
options:["Retain the sloping boards and the sensation of standing at sea.","Lay a level floor so chairs stand evenly for diners.","Close the deck and sell tickets to a different vessel."]},
Case{problem:"A folk dance has an unusual extra beat. Pick the version to teach at the open day.",
options:["Have the group learn the local syncopation, including the hitch.","Set it in regular fours so first timers can join immediately.","Offer a talk on ticket prices instead of dancing."]},
Case{problem:"An early computer game runs at a flickering frame rate. The archive asks how to present it.",
options:["Emulate the original timing, pauses and all.","Interpolate frames for comfortable viewing by today's audience.","Show the hardware invoice in place of gameplay."]},
Case{problem:"A volunteer needs to repair an irrigation loop. The bypass is open. Choose the support package.",
options:["Mark the pressure difference on the diagram and ask which branch could explain it.","Provide a numbered valve sequence that closes the bypass and restores flow.","Offer a catalogue of indoor lamps."]},
Case{problem:"A ceramicist is trying to reproduce a glaze. You have the kiln notes and the successful mixture.",
options:["Send two trial tiles with one variable changed and invite comparison.","Send the precise proportions and firing curve for the desired finish.","Recommend a new shopfront colour."]},
Case{problem:"A novice conductor asks how to bring in the brass after a long silence. Pick a coaching approach.",
options:["Point out the returning bass figure and have them locate the entrance.","Annotate the exact bar and demonstrate the cue to copy.","Discuss the cost of auditorium lighting."]},
Case{problem:"A community garden organiser is stuck fitting stalls into an awkward courtyard. Which attachment should accompany your reply?",
options:["A scale outline and movable pieces to explore possible arrangements.","A final allocation with each stall's position and dimensions already marked.","The agenda from a neighbouring choir's meeting."]}
];
