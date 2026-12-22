"use strict";

// Partagé par la fenêtre du PC (index.html) et la page du téléphone (phone.html).

// Mot du nom du son → emoji, quand le son n'a ni image ni emoji choisi.
const AUTO_EMOJIS = [
  [/(chèvre|chevre|goat)/, "🐐"],
  [/(\bchat\b|\bcats?\b|miaou|meow)/, "🐱"],
  [/(chien|\bdogs?\b|wouf|woof|bark)/, "🐶"],
  [/(canard|duck|\bcoin coin)/, "🦆"],
  [/(vache|\bcow|meuh)/, "🐄"],
  [/(rire|rigol|laugh|\blol\b|mdr|ptdr|haha|\bxd\b)/, "😂"],
  [/(bruh|bro+h)/, "😐"],
  [/(explos|boom|kaboom|bomb|nuke)/, "💥"],
  [/(\bfeu\b|fire|flamme|burn)/, "🔥"],
  [/(\bmort|dead|death|\brip\b|skull|crâne|crane)/, "💀"],
  [/(\bcri\b|\bcris\b|scream|hurle|aaa+h?)/, "😱"],
  [/(applau|\bclap|bravo)/, "👏"],
  [/(fête|\bfete|party|victoire|victory|\bwin\b|\bgg\b)/, "🎉"],
  [/(\bfail|perdu|\blose|loser|\bsad\b|triste|trombone|womp)/, "😢"],
  [/(sirène|sirene|siren|alarm|alerte|police)/, "🚨"],
  [/(\bpet\b|fart|prout)/, "💨"],
  [/(cloche|\bbell|\bding|\bdong)/, "🔔"],
  [/(tambour|drum|ba dum|rimshot|tss)/, "🥁"],
  [/(trompette|trumpet|airhorn|klaxon|\bhorn|\bmlg\b)/, "📯"],
  [/(music|musique|\bsong|chanson|\bbeat|remix)/, "🎵"],
  [/(\bwow\b|\bomg\b|ohlala|oh la la|surpris)/, "😮"],
  [/(\bnon\b|\bnope\b|\bno+\b|\bstop\b)/, "🙅"],
  [/(\boui\b|\byes\b|yeah|\bok\b)/, "👍"],
  [/(\bsus\b|among us|impost)/, "🔴"],
  [/(\bvine\b|\bthud\b|bonk)/, "🪨"],
  [/(clown|honk)/, "🤡"],
  [/(angry|colère|colere|\brage\b|énervé|enerve)/, "😡"],
  [/(coeur|cœur|\blove|amour|bisou|kiss)/, "❤️"],
  [/(argent|money|cash|cha-?ching)/, "💰"],
  [/(fantôme|fantome|ghost|\bboo\b)/, "👻"],
  [/(bonjour|hello|salut|coucou)/, "👋"],
  [/(dodo|sleep|ronfl|snore)/, "😴"],
  [/(manger|\beat\b|miam|food|pizza)/, "🍕"],
  [/(voiture|\bcar\b|vroom|drift)/, "🏎️"],
  [/(pistolet|\bgun|gunshot|\bbang\b)/, "🔫"],
  [/(épée|\bepee|sword|ninja)/, "⚔️"],
  [/(bébé|\bbebe|\bbaby)/, "👶"],
  [/(prière|priere|\bpray|amen|hallelujah|alléluia)/, "🙏"],
  [/(question|\bhein\b|\bhuh\b|\bquoi\b|\bwhat\b)/, "❓"],
];

function autoEmoji(name) {
  const text = ` ${name.toLowerCase()} `;
  for (const [re, emoji] of AUTO_EMOJIS) if (re.test(text)) return emoji;
  return null;
}
