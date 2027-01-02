"""A small shop that only stands for a real project, for the pictures and checks
of the phone app's files, changes and terminals."""

import os
import struct
import subprocess
import time
import zlib

QUEUE = '''//! Jobs that wait for a worker.

use std::{collections::VecDeque, time::Duration};

/// How long a worker sleeps when there is nothing to do.
const PAUSE: Duration = Duration::from_millis(50);

#[derive(Debug, Default)]
pub struct Queue {
    jobs: VecDeque<Job>,
    done: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub order: u64,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Receipt,
    Refund,
    Shipping,
}

impl Queue {
    pub fn push(&mut self, job: Job) {
        self.jobs.push_back(job);
    }

    /// Works through the jobs until none is left.
    pub fn run(&mut self, work: impl Fn(&Job) -> bool) -> usize {
        loop {
            std::thread::sleep(PAUSE);
            let Some(job) = self.jobs.pop_front() else {
                continue;
            };
            if work(&job) {
                self.done += 1;
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.jobs.is_empty()
    }

    pub fn done(&self) -> usize {
        self.done
    }
}
'''

FIXED = QUEUE.replace('''        loop {
            std::thread::sleep(PAUSE);
            let Some(job) = self.jobs.pop_front() else {
                continue;
            };
            if work(&job) {
                self.done += 1;
            }
        }
''', '''        // An empty queue ends the run, or the worker would never stop.
        while let Some(job) = self.jobs.pop_front() {
            if work(&job) {
                self.done += 1;
            } else {
                self.jobs.push_back(job);
                std::thread::sleep(PAUSE);
            }
        }
        self.done
''').replace('''    pub fn done(&self) -> usize {
        self.done
    }
''', '''    pub fn done(&self) -> usize {
        self.done
    }

    pub fn waiting(&self) -> usize {
        self.jobs.len()
    }
''')

FILES = {
    "README.md": '''# Web shop

A small shop that sends **receipts**, refunds and parcels.

## Start it

```sh
cargo run -- --port 8080
```

| Part | Folder |
| --- | --- |
| Orders and jobs | `src` |
| Pages | `web` |

- [x] Receipts by mail
- [ ] Refunds without a call
''',
    "Cargo.toml": '[package]\nname = "web-shop"\nversion = "0.3.0"\nedition = "2024"\n',
    ".gitignore": "/target\n",
    "src/main.rs": '''mod orders;
mod queue;

use queue::{Job, Kind, Queue};

fn main() {
    let mut queue = Queue::default();
    for order in orders::open() {
        queue.push(Job { order: order.id, kind: Kind::Receipt });
    }
    let sent = queue.run(|job| {
        println!("Sent the receipt for order {}", job.order);
        true
    });
    println!("{sent} receipts sent");
}
''',
    "src/queue.rs": QUEUE,
    "src/orders.rs": '''/// An order that was paid.
pub struct Order {
    pub id: u64,
    pub total: f64,
}

pub fn open() -> Vec<Order> {
    vec![Order { id: 1041, total: 29.9 }, Order { id: 1042, total: 8.5 }]
}
''',
    "src/old_mailer.rs": "// Nothing uses this any more.\npub fn send() {}\n",
    "web/cart.ts": '''export type Line = { name: string; price: number; count: number };

/** What the whole cart costs, in cents so that nothing is lost to rounding. */
export function total(lines: Line[]): number {
  return lines.reduce((sum, { price, count }) => sum + Math.round(price * 100) * count, 0);
}
''',
    "web/shop.css": ".cart {\n  display: grid;\n  gap: 12px;\n  color: #1d4ed8;\n}\n",
}


def logo(red, green, blue):
    """A round sign on white, as a PNG."""
    size = 160
    rows = b""
    for y in range(size):
        rows += b"\0"
        for x in range(size):
            far = ((x - 80) ** 2 + (y - 80) ** 2) ** 0.5
            inside = far < 64 and not (abs(x - 80) < 30 and 62 < y < 98)
            rows += bytes((red, green, blue) if inside else (255, 255, 255))

    def part(kind, data):
        check = zlib.crc32(kind + data)
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", check)

    head = struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + part(b"IHDR", head)
            + part(b"IDAT", zlib.compress(rows)) + part(b"IEND", b""))


def home(folder):
    """A home folder whose shell looks the same on every computer."""
    folder.mkdir(parents=True, exist_ok=True)
    (folder / ".bashrc").write_text(
        "PS1='\\[\\e[1;34m\\]\\W\\[\\e[0m\\] $ '\nalias ls='ls --color=always'\nHISTFILE=\n"
    )
    (folder / ".gitconfig").write_text(
        "[user]\n\tname = Sam\n\temail = sam@example.com\n[init]\n\tdefaultBranch = main\n"
        "[color]\n\tui = always\n[core]\n\tpager = cat\n"
    )
    return {"HOME": str(folder), "SHELL": "/bin/bash"}


def fill(project, env):
    """Two commits, the second on a branch, and changes that are not in one."""
    def git(*args, check=True):
        subprocess.run(["git", "-C", project, *args], env={**os.environ, **env},
                       check=check, capture_output=True)

    def write(name, words):
        file = project / name
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(words if isinstance(words, bytes) else words.encode())

    project.mkdir(parents=True, exist_ok=True)
    git("init", "-q", "-b", "main")
    for name, words in FILES.items():
        write(name, words)
    write("assets/logo.png", logo(37, 87, 224))
    # More than one screen, and more than one megabyte.
    write("data/prices.csv", "".join(f"{at},Article {at},{at % 90 + 0.99}\n" for at in range(60_000)))
    git("add", "-A")
    git("commit", "-qm", "Sell things")
    git("switch", "-qc", "fix-queue")
    write("src/orders.rs", FILES["src/orders.rs"].replace("An order that was paid", "An order that was paid and not sent yet"))
    git("commit", "-qam", "Say which orders are open")
    write("src/queue.rs", FIXED)
    write("tests/queue.rs", '''use web_shop::queue::Queue;

#[test]
fn an_empty_queue_ends_at_once() {
    assert_eq!(Queue::default().run(|_| true), 0);
}
''')
    write("assets/logo.png", logo(4, 130, 84))
    (project / "src/old_mailer.rs").unlink()
    (project / "web/shop.css").rename(project / "web/cart.css")
    git("add", "-A", "web")
    # Git looks again at files that are as new as its index.
    time.sleep(1.1)
    git("update-index", "--refresh", check=False)
