#!/usr/bin/env python3
"""Breaks the code one way at a time, and shows that the proofs refuse each fault.

    tools/break_proofs.py FOLDER [PACKAGE...]

copies the repository to FOLDER, which has to be beside this one, where the copy finds
Rattle. There it makes each change below, asks Rattle for the goals that are left open, and
takes the change back. Each fault could make the program panic or run forever, so each has
to leave a goal open. That the build just fails isn't enough. The harmless changes at the
end look alike, but another check makes up for them, so they have to be accepted.

PACKAGE is one such as `yamux` or `peer`. Without any, all are tried. `BAZEL` can name
another program than `bazel`.
"""

import os
import re
import shutil
import subprocess
import sys

# The package, the file, what goes wrong, and what is replaced by what.
FAULTS = [
    ("p2p_wire", "varint.rs", "a shift by too much", [
        ("        if size >= 9 {\n            return Err(BadVarint);\n        }\n        value", "        value")]),
    ("p2p_wire", "varint.rs", "a loop without an end", [("        left >>= 7;", "        left = left >> 7 | 0x80;")]),
    ("p2p_wire", "varint.rs", "a slice past the end", [
        ("            match bytes.get(size..) {\n                Some(rest) => match rest.split_at_checked(length as usize) {\n                    Some((message, after)) => Framed::Message(message, after),\n                    None => Framed::Part,\n                },\n                None => Framed::Part,\n            }",
         "            let end = size + length as usize;\n            Framed::Message(&bytes[size..end], &bytes[end..])")]),
    ("p2p_wire", "protobuf.rs", "a shift by too much", [("        if shift > 63 {\n            return None;\n        }\n", "")]),
    ("p2p_wire", "protobuf.rs", "a slice past the end", [
        ("    match rest.split_at_checked(skipped) {\n        Some((_, after)) => Ok(Some((Field::Other, after))),\n        None => Err(BadMessage),\n    }",
         "    Ok(Some((Field::Other, &rest[skipped..])))")]),
    ("p2p_address", "base58.rs", "a division by zero", [
        ("*place = carry.checked_rem(to).unwrap_or(0) as u8;", "*place = (carry % to) as u8;")]),
    ("p2p_address", "peer.rs", "a slice past the end", [
        ("        match self.bytes.get(..self.size as usize) {\n            Some(bytes) => bytes,\n            None => &self.bytes,\n        }",
         "        &self.bytes[..self.size as usize]")]),
    ("p2p_address", "keys.rs", "an index past the end", [("    let mut i = 32;", "    let mut i = 33;")]),
    ("p2p_address", "keys.rs", "a loop without an end", [
        ("    while let [0, rest @ ..] = digits {\n        digits = rest;\n    }", "    while let [0, ..] = digits {}")]),
    ("p2p_address", "multiaddr.rs", "a loop without an end", [
        ("            if after.len() >= rest.len() || parts.len() >= MOST_PARTS {", "            if parts.len() >= MOST_PARTS {"),
        ("            rest = after;\n        }\n        Some(Multiaddr { parts })", "            let _ = after;\n        }\n        Some(Multiaddr { parts })")]),
    ("p2p_sha256", "sha256.rs", "an index past the end", [("while i < 64 {", "while i < 65 {")]),
    ("p2p_table", "map.rs", "a division by zero", [(".checked_rem(count).unwrap_or(0)", " % count")]),
    ("p2p_snappy", "decompress.rs", "an underflow", [("if offset == 0 || offset > out.len() {", "if offset == 0 {")]),
    ("x25519", "curve.rs", "an overflow", [
        ("t[i + j] = t[i + j].wrapping_add(a[i].wrapping_mul(b[j]));", "t[i + j] += a[i] * b[j];")]),
    ("p2p_secp256k1", "secp256k1.rs", "an index past the end", [
        ("table.get((digit.unsigned_abs() / 2) as usize)", "Some(&table[(digit.unsigned_abs() / 2) as usize])"),
        ("            let Some(point) = Some", "            #[allow(irrefutable_let_patterns)]\n            let Some(point) = Some")]),
    ("p2p_secp256k1", "field.rs", "an index past the end", [("while i <= n {", "while i <= n + 2 {")]),
    ("multistream", "negotiation.rs", "an index past the end", [
        ("        let Some(protocol) = self.protocols.get(place) else {\n            return Step::Failed;\n        };",
         "        let protocol = &self.protocols[place];")]),
    ("noise", "pattern.rs", "a nonce that overflows", [("self.next = number.checked_add(1)?;", "self.next = number + 1;")]),
    ("noise", "pattern.rs", "an underflow", [("let size = sealed.len().checked_sub(TAG)?;", "let size = sealed.len() - TAG;")]),
    ("noise", "session.rs", "a slice past the end", [
        ("    rest.split_at_checked(u16::from_be_bytes(*length) as usize)", "    Some(rest.split_at(u16::from_be_bytes(*length) as usize))")]),
    ("yamux", "frame.rs", "an index past the end", [("b[10], b[11]]", "b[11], b[12]]")]),
    ("yamux", "connection.rs", "a slice past the end", [
        ("        let Some((data, rest)) = bytes.split_at_checked(size) else {\n            return bytes;\n        };",
         "        let (data, rest) = bytes.split_at(self.data_left as usize);")]),
    ("yamux", "connection.rs", "an underflow", [
        ("stream.receive_window.saturating_sub(header.length)", "stream.receive_window - header.length")]),
    ("yamux", "connection.rs", "an overflow", [
        ("stream.send_window.saturating_add(header.length)", "stream.send_window + header.length")]),
    ("mplex", "frame.rs", "a slice past the end", [
        ("        let Some(rest) = bytes.get(size..) else {\n            return Ok(None);\n        };",
         "        let rest = &bytes[size..];")]),
    ("mplex", "connection.rs", "a slice past the end", [
        ("        let Some((data, rest)) = bytes.split_at_checked(size) else {\n            return bytes;\n        };",
         "        let (data, rest) = bytes.split_at(self.data_left as usize);")]),
    ("mplex", "connection.rs", "an underflow", [("stream.unread.saturating_sub(size)", "stream.unread - size")]),
    ("mplex", "connection.rs", "an overflow that a peer chooses", [
        ("stream.unread.saturating_add(size)", "stream.unread + size")]),
    ("mplex", "connection.rs", "an overflow after too many streams", [
        ("self.next = id.checked_add(1)?;", "self.next = id + 1;")]),
    ("identify", "message.rs", "a slice past the end", [
        ("    match text.get(..LONGEST) {\n        Some(start) => start.to_vec(),\n        None => text.to_vec(),\n    }",
         "    text[..LONGEST].to_vec()")]),
    ("gossipsub", "random.rs", "a division by zero", [
        ("for _ in 0..count.min(left.len()) {", "for _ in 0..count {"),
        ("self.next().checked_rem(left.len() as u64).unwrap_or(0) as usize", "(self.next() % left.len() as u64) as usize")]),
    ("gossipsub", "peer.rs", "an index past the end", [("        if place >= self.counters.len() {", "        if place > self.counters.len() {")]),
    ("gossipsub", "router.rs", "a division by zero", [
        ("self.beat.checked_rem(config.opportunistic_ticks) == Some(0)", "self.beat % config.opportunistic_ticks == 0")]),
    ("gossipsub", "router.rs", "an underflow", [
        ("let from = self.beat.saturating_sub(config.history_gossip);", "let from = self.beat - config.history_gossip;")]),
    ("gossipsub", "router.rs", "an overflow that a peer chooses", [
        ("seconds.saturating_mul(1000)", "(seconds * 1000)")]),
    ("gossipsub", "router.rs", "an index into an empty list", [
        ("if let Some((_, median, _)) = mesh.get(mesh.len() / 2) {", "if let (_, median, _) = &mesh[mesh.len() / 2] {")]),
    ("gossipsub", "router.rs", "a division by zero", [
        ("turn.checked_rem(self.config.swap_ticks) == Some(0)", "turn % self.config.swap_ticks == 0")]),
    ("gossipsub", "router.rs", "an index past the end", [
        ("                if let Some(is_used) = used.get_mut(*place) {\n                    *is_used = true;\n                }",
         "                used[*place] = true;")]),
    ("gossipsub", "timing.rs", "an underflow", [
        ("timed.had.push((number, now.saturating_sub(timed.since)));", "timed.had.push((number, now - timed.since));")]),
    ("gossipsub", "quick.rs", "a loop without an end", [("            rest = after;\n", "")]),
    ("gossipsub", "quick.rs", "a shift by too much", [("word = word << 8 |", "word = word << text.len() |")]),
    ("gossipsub", "waste.rs", "a division by zero", [
        ("sum.checked_div(shares).unwrap_or(0)", "(sum / self.by_origin.len())")]),
    ("gossipsub", "waste.rs", "an overflow that peers choose", [
        ("*sent = sent.saturating_add(new);", "*sent += new;")]),
    ("p2p_connection", "connection.rs", "an underflow", [
        ("data.len().saturating_sub(rest.len())", "(data.len() - rest.len())")]),
    ("p2p_connection", "connection.rs", "an index past the end", [
        ("if let Some(protocol) = self.multiplexers.get(place) {", "{\n                        let protocol = &self.multiplexers[place];")]),
    ("peer", "link.rs", "a slice past the end", [
        ("        let Some(bytes) = buffer.get(..size) else {\n            return news;\n        };", "        let bytes = &buffer[..size + 1];")]),
    ("peer", "never_panics.rt", "a clock that may panic", [("UNIX_EPOCH.try_elapsed()", "UNIX_EPOCH.elapsed()")]),
    ("peer", "commands.rs", "a panic if nobody reads the output", [
        ("print(&format!(\"{:>7} {words}\\n\", time));", "println!(\"{:>7} {words}\", time);")]),
    ("vectors", "checks.rs", "an overflow", [("all = all.saturating_add(1);", "all += 1;")]),
]

HARMLESS = [
    ("gossipsub", "random.rs", "the loop doesn't run for a count of 0", [
        ("self.next().checked_rem(left.len() as u64).unwrap_or(0) as usize", "(self.next() % count as u64) as usize")]),
    ("yamux", "connection.rs", "the size was cut to what is there", [
        ("        let Some((data, rest)) = bytes.split_at_checked(size) else {\n            return bytes;\n        };",
         "        let (data, rest) = bytes.split_at(size);")]),
    ("mplex", "connection.rs", "the size was cut to what is left", [
        ("self.data_left.saturating_sub(size as u32)", "self.data_left - size as u32")]),
    ("gossipsub", "router.rs", "a topic was just added", [
        ("let place = self.topics.len().saturating_sub(1);", "let place = self.topics.len() - 1;")]),
]


def folder_of(package):
    return {"peer": "bin/", "vectors": "tests/"}.get(package, "crates/") + package


def open_goals(folder, package):
    """Whether Rattle refuses the package, and the goals that it leaves open."""
    target = "//%s:%s.dev" % (folder_of(package), package)
    command = [os.environ.get("BAZEL", "bazel"), "run", "--color=no", "--curses=no"]
    result = subprocess.run(
        command + [target], cwd=folder, capture_output=True, text=True, check=False
    )
    text = result.stdout + result.stderr
    return result.returncode != 0, re.findall(r"^    goal (\S+?)(?:, line \d+)? :", text, re.M)


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    here = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    folder = os.path.abspath(sys.argv[1])
    if os.path.dirname(folder) != os.path.dirname(here) or folder == here:
        sys.exit("FOLDER has to be beside " + here)
    if os.path.exists(folder):
        sys.exit(folder + " exists already")
    chosen = sys.argv[2:]
    skipped = shutil.ignore_patterns("target", ".git", "bazel-*", ".claude")
    shutil.copytree(here, folder, ignore=skipped)
    wrong = tried = 0
    for changes, is_harmless in ((FAULTS, False), (HARMLESS, True)):
        for package, file, what, replacements in changes:
            if chosen and package not in chosen:
                continue
            path = os.path.join(folder, folder_of(package), "src", file)
            with open(path, encoding="utf-8") as source:
                original = source.read()
            text = original
            for old, new in replacements:
                if old not in text:
                    sys.exit("%s/%s has no longer: %s" % (package, file, old))
                text = text.replace(old, new)
            with open(path, "w", encoding="utf-8") as out:
                out.write(text)
            refused, goals = open_goals(folder, package)
            with open(path, "w", encoding="utf-8") as out:
                out.write(original)
            is_right = not refused if is_harmless else refused and bool(goals)
            tried += 1
            wrong += not is_right
            found = ", ".join(goals[:3]) or ("refused without a goal" if refused else "accepted")
            print("%s %s/%s: %s (%s)" % ("ok   " if is_right else "WRONG", package, file, what, found), flush=True)
    print("%d changes, %d wrong" % (tried, wrong))
    sys.exit(wrong > 0)


if __name__ == "__main__":
    main()
