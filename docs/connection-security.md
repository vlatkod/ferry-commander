# Security of connections over Wi-Fi

Planned for [version 1.1](requirements.md#version-11-planned). None of this is released.

With Wi-Fi, other devices can reach Freight Commander for the first time. This document says
who could try to misuse that, what protects against it, and which decisions follow. A change
to pairing, encryption, the message format or the Android app has to keep to it, or change it
in the same pull request.

## What is worth protecting

| What | Why |
|---|---|
| Files on the phone and on the Mac | Reading, changing or deleting them is the worst that can happen |
| Names of files and folders, sizes and dates | They say a lot about a person, even without the contents |
| The private key of each installation | Whoever has it can pretend to be that phone or Mac |
| The list of paired devices | Whoever can add an entry gets access |
| The import history | It names the photos of a phone |
| Where a person is | A device that always announces the same thing can be recognised in other networks |

## Who could try

| Who | Can | Can't |
|---|---|---|
| **Somebody in the same network** | Read, change, delay and send packets, answer in place of the Mac or the phone, connect to open ports | See the screens |
| **Somebody who can see the screen** | Scan or photograph the code | Press buttons on the Mac |
| **A paired device that turned bad**, or was stolen while unlocked | Send any message that the format allows, and any nonsense | Reach what the person doesn't share |
| **A device that was removed** | Keep its key and everything it knew before | Get any answer about files |
| **Another app on the phone, or program on the Mac** | Call what the app makes reachable, connect over the device's own network | Read the app's private storage |
| **A file with a hostile name or content** | Reach every place that shows, stores or decodes it | |

## How a connection works

1. The **Mac listens** on a port that the system chooses. It does so only while phones are
   being added, or once at least one phone is paired and the app is open.
2. The **phone connects**, after the person on the phone started it.
3. TLS 1.3 encrypts everything, and each side proves that it has its private key.
4. Each side compares the other's fingerprint with the one it stored. Without a match, only
   pairing is possible, and only while the Mac shows the code.
5. The Mac sends requests, and the phone answers.

Until step 4 is through, neither side sends a name, a model, a version of the system or
anything about files.

## Decisions

**Encryption.** TLS 1.3 only, from [`rustls`](https://github.com/rustls/rustls) with `ring`.
Older versions of TLS are not compiled in. Session tickets, resumption and early data are
off: early data can be replayed, and connections last long enough not to need the rest.
Nothing here is our own cryptography.

**Identity.** Each installation makes one key pair, ECDSA with P-256. Android's Keystore can
make and use such a key on every version that the app supports, so that the private key itself
never reaches the app. The two
sides show each other the public key alone, as in [RFC 7250](https://www.rfc-editor.org/rfc/rfc7250).
There is no certificate authority and no certificate to read, so names, dates and chains
can't be faked or misread. The fingerprint is the SHA-256 of the public key, in the form in
which TLS sends it.

**Both sides prove their key.** A connection without the key of the client is refused in the
handshake. The code that replaces the usual check of certificates still checks the signature
of the handshake. A test proves that a copied public key without its private key gets nowhere.

**Pairing with the code.** The code holds 128 bits of the Mac's fingerprint and a random key
of 128 bits for one use. The phone compares the fingerprint first, and sends the key only
after that. The Mac compares the key in constant time, throws it away after the first use,
after two minutes or when the code disappears, and then asks its user.

**Pairing with an address.** Without the code, the phone can't know that it reached the right
Mac. Both screens therefore show six digits, computed as in the numeric comparison of
Bluetooth (Core Specification, volume 2, part H, "Simple Pairing"):

1. The Mac sends a commitment: a hash of its random number and both fingerprints.
2. The phone sends its random number.
3. The Mac reveals its random number, and the phone checks the commitment.
4. Both compute the digits from both random numbers and both fingerprints.

The commitment is what makes six digits enough. Somebody in the middle has to choose before
knowing the digits, so an attempt succeeds once in a million. Each attempt needs a person who
compares, and after three that failed the Mac needs a new start. The person has to confirm
**on both sides**. "Allow" is never the default button.

**Keys at rest.**

| Where | How |
|---|---|
| Mac app | Keychain, for this device only, not synchronised |
| Android app | Keystore, not exportable. Left out of backups together with the list of Macs |
| Terminal app | A file that only this user can read, in the folder for its settings. A command that is started by hand or by a script can't count on a Keychain without questions. Every other program of the same user could read it, as with the keys of `ssh` |

**What is announced.** Bonjour shows a random name that changes with every start of the app,
and the port. No name of the person, the Mac or the phone, no model and no fingerprint. A
paired phone tries what it finds, and the fingerprint decides. macOS itself announces the
name of the Mac to its network, whether Freight Commander runs or not.

## Threats and protection

| # | Threat | Protection | Issue |
|---|---|---|---|
| 1 | Listening in the network | TLS 1.3 (SEC-1) | #120 |
| 2 | Answering in place of the Mac or the phone | Both sides check the stored fingerprint (SEC-1) | #120 |
| 3 | Sitting in the middle while pairing | Fingerprint in the code, or digits with a commitment (PAIR-3) | #121 |
| 4 | Using a photo of the code | One use, two minutes, and the person on the Mac has to allow it (PAIR-1) | #121 |
| 5 | Guessing keys or digits | 128 bits, and limits for attempts (SEC-5) | #121 |
| 6 | Making somebody tap "Allow" out of habit | Only while the code is on the screen, never the default button, and one question at a time | #127, #139 |
| 7 | Coming back after being removed | The entry is deleted first, then the open connection ends (SEC-4) | #121, #128 |
| 8 | Messages that crash the reader or fill the memory | Limits before memory is taken, no recursion without a limit, and random tests (SEC-5, WIFI-5) | #119 |
| 9 | Many connections, or slow ones that never finish | Limits for number and time, before and after the handshake (SEC-5) | #120 |
| 10 | Paths that lead out of the shared folders | Names are checked on both sides, and each folder is opened one step at a time without following links (WIFI-6) | #114, #122 |
| 11 | A Mac that asks for more than the person shares | The phone checks every request against Android's current permission (SHR-1) | #122, #132 |
| 12 | A phone that sends wrong names, sizes or contents | Same checks as for USB: names, free space, sizes, the mark for files from outside (TRF-13) | #124, #131 |
| 13 | Another app that starts or controls a connection | Services and receivers aren't exported, and the quick settings button needs Android's own permission | #129, #130 |
| 14 | Pictures that attack a decoder | Only the systems' own decoders, with limits for sizes | #134 |
| 15 | Recognising a person in other networks | A new random name with each start (SEC-3) | #125 |
| 16 | Names of files in logs, notifications or on the locked screen | They aren't logged, and the notification hides them on the locked screen | #129 |
| 17 | A connection the person forgot | A permanent notification with Stop, and only the phone starts a connection (AND-8) | #129 |
| 18 | A library with a weakness | Exact versions, the daily check for advisories, and few libraries | #120 |
| 19 | A changed app from somewhere else | Signed releases with checksums | #143 |

## What isn't protected

- **An unlocked phone or Mac in the wrong hands.** Whoever can use it can also use the app.
- **Malware with the rights of the user** on the Mac, or with root on the phone.
- **That two devices talk to each other.** Somebody in the network sees addresses, times and
  amounts of data, and that Freight Commander is announced. Somebody who connects to the Mac
  gets its public key, which stays the same. It can be used to recognise this Mac again.
- **Being blocked.** Somebody in the network can always disturb a connection. The copies wait
  then, and nothing is lost.
- **Files after they were copied.** They are as safe as the folder they are in.
- **The cable.** There, Android decides what is shared, and nothing is encrypted.

## Before the release

- Every line of the table has a test, or a reason here why not.
- Somebody independent reviews this document and the code (SEC-6).
