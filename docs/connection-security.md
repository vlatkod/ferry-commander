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
| **Another app on the phone, or program on the Mac** | Call what the app makes reachable, connect over the device's own network | Read the private storage of the Android app, or the files of another user of the Mac |
| **A file with a hostile name or content** | Reach every place that shows, stores or decodes it | |

## How a connection works

1. The **Mac listens** on a port that the system chooses. It does so only while phones are
   being added, or once at least one phone is paired and the app is open.
2. The **phone connects**, after the person on the phone started it.
3. TLS 1.3 encrypts everything, and each side proves that it has its private key.
4. Each side compares the other's fingerprint with the one it stored. The phone does so inside
   the handshake, before it shows its own key, and it sends no server name. Without a match,
   only pairing is possible, and only while the Mac shows the screen for it.
5. The Mac sends requests, and the phone answers.

Until step 4 is through, neither side sends a name, a model, a version of the system or
anything about files. The first message has only the versions of the
[message format](wifi-messages.md#hello), so that both can say if one needs an update. Only
pairing with an address shows the key of the phone to a Mac that it doesn't know yet.

## Decisions

**Encryption.** TLS 1.3 only, from [`rustls`](https://github.com/rustls/rustls) with
[AWS-LC](https://github.com/aws/aws-lc-rs). The first plan was `ring`, but `rustls` advises against
it since version 0.23.48, because it has nothing against quantum computers. With AWS-LC, both
sides agree on a key with X25519 and ML-KEM together, so a recording made today can't be read
later either, even if one of the two is broken by then.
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

**Pairing.** There are two ways to start, and both end with the same comparison:

- **With the code.** It holds 128 bits of the Mac's fingerprint and a random key of 128 bits for
  one use. The phone compares the fingerprint inside the handshake and sends the key only after
  the person on the phone agreed. The Mac compares the key in constant time and throws it away
  after the first use, after two minutes, or when the code disappears.
- **With an address.** The phone can't know yet whether it reached the right Mac. Only the
  comparison tells.

A code can also be a trap: on a sticker or a website, it would pair the phone with somebody
else's Mac. So **the phone asks too**, before it sends the key: "Give this Mac access to all
files?", or to photos. Codes are read only by the scanner in the app. They aren't links, and no
other app and no web page can start pairing.

**The comparison** follows the numeric comparison of Bluetooth (Core Specification, volume 2,
part H, "Simple Pairing"):

1. The Mac sends a commitment to its random number.
2. The phone sends its random number.
3. The Mac reveals its random number, and the phone checks the commitment.
4. Both screens show six digits, and both persons, usually the same one, confirm that they are
   equal.

| Value | How |
|---|---|
| Random numbers | 128 bits each, new for every attempt |
| Commitment | SHA-256 of: the label for commitments, the version, the kind of pairing, the fingerprint of the Mac, the fingerprint of the phone, the exporter value of this TLS connection, the Mac's number |
| Digits | The first 32 bits of SHA-256 of: the label for digits, the same fields, the phone's number. Modulo 1,000,000, with leading zeros |

The labels have 32 bytes: "Freight Commander, commitment v1" and "Freight Commander, six digits v1".
The version has 2 bytes, the highest first, and the kind 1 byte: 1 for the code and 2 for the
address. Every field has a fixed length. The fingerprints are those of this handshake, never those from
a message. The Mac accepts only the kind of pairing that its screen shows. Neither side stores
anything before both have confirmed.

The commitment is what makes six digits enough: somebody in the middle has to choose before
knowing the digits, so an attempt succeeds once in a million. For that, no attempt may be
silent:

- An attempt has failed, **on both sides**, if the exchange of random numbers began and didn't
  end with two confirmations. A connection that just ends counts too, and so does a Mac that
  says "no" after it has seen the number of the phone, because by then it can know the digits.
- The phone never tries again by itself. After three failures, each side needs a new start by
  its user.
- Only one pairing runs at a time. If the key of a code arrives a second time while the question
  is open, somebody else has seen the code, and the pairing is cancelled.
- Sleep ends pairing. The two minutes of a code, and three minutes for the whole attempt, are
  measured with a clock that goes on during sleep.
- A side says that it has saved the other one only after it did. If the other one couldn't, both
  forget what they have just saved, so neither screen says "paired" alone.

The name that a phone gives itself is untrusted text. It has a largest length and is shown
without control characters and others that can't be seen. The questions name the digits, and "Allow" is never the default
button.

**Removing.** Checking the entry of a device and registering its connection happen under one
lock, which removing takes too. So no connection slips through that was checked a moment before.
Removing also cancels an open pairing, and the phone looks at the entry before each answer.

**Limits.** On the Mac, 16 connections can be in the handshake at the same time, 3 of them from one
address, and each has 10 seconds. After 20 failures within a minute, an address waits until the
minute is over. A device has only one connection, and a new one replaces the old one. While
pairing is open, up to 4 unknown devices can be connected (2 from one address), for three minutes at most, and only with
messages of up to 64 bytes.

**Keys at rest.**

| Where | How |
|---|---|
| Mac app, App Store | Made in the Secure Enclave, which never gives the private part away. What the app stores opens only in the Secure Enclave of this Mac. It is in the data protection keychain, for this device only, not synchronised |
| Mac app, Homebrew | The same key, but in the login keychain, because the other one needs a provisioning profile. Not synchronised. Backups of the Mac include it, but it is of no use on another Mac |
| Both, on a Mac without a Secure Enclave | An ordinary key in the same places. In the login keychain, a backup then includes the key itself |
| Android app | Keystore, not exportable. Left out of backups together with the list of Macs |
| Terminal app | A file with the mode 0600, left out of Time Machine. The app refuses to use it if it belongs to somebody else, or if its mode lets others read it. A command that is started by hand or by a script can't count on a Keychain without questions. Every other program of the same user could read it, as with the keys of `ssh` |

**The list of phones** on the Mac is `phones.json` in the app's own folder, with the mode 0600. It
holds a random number, the fingerprint, the name and the day for each phone. It isn't secret, but
whoever can write it can let a phone in. That is any program of the same user, or with the App
Store version, any that may open the data of other apps. It is left out of backups, so that a
backup can't bring back a phone that was removed. A damaged list counts as empty, and one that
can't be read lets nobody in and is never replaced. If a phone can't be saved it isn't added, and
if one can't be removed from the list the app says so, because it would be known again after the
next start. Saving and removing happen under one lock, so a phone that is added again at the moment
when it is removed doesn't stay in the file.

A key from the Secure Enclave is never in the memory of the app. The others are while they are in
use. A key that can't be read is never replaced, because no phone would know the Mac any more: the
app says so instead, and only the person can decide to make a new one and pair the phones again.
That is needed after everything was moved to a new Mac, whose Secure Enclave can't open the old
key. A check value is stored with the key, because CryptoKit ends the app for some damaged ones.
The Secure Enclave opens others and refuses only to sign with them, so the app also signs something
once before it relies on its key. The App Store version and the Homebrew version have different
keys, and each looks only in its own keychain, so a phone has to be paired with each.

**What is announced.** Bonjour shows a random name, a random host name, the address and the port.
Both names are new with every start of the app, in every other network and after every sleep. No
name of the person, the Mac or the phone, no model and no fingerprint. The usual way to announce a
service uses the name of the Mac as its host name. So the app registers a host name of its own for
the address, as `dns-sd -P` does, and announces each address only in its own network.

The Mac looks at its addresses every two seconds. So right after a change or after sleep, the old
names can be seen in the new network for up to two seconds. A change to another network in which
the Mac has the same address, without sleep in between, isn't noticed. Then the names stay.

**Finding a Mac again.** Anybody can announce anything, so an address is only a hint. The phone
asks at each one who is there: the Mac proves its key, and the phone hangs up before it shows its
own. It connects only to a Mac that it knows. It asks only at addresses that can be in the same
network, never on the internet or on the phone itself, and remembers at most 16. It asks each at
most about ten times a minute, however often it is announced, because the Mac refuses a phone after
20 failures. Whoever fills the 16 can keep it from finding a Mac by its announcement, but not at the
address where it was the last time, which always has a place and is asked first. A Mac that doesn't know the phone any more, or that was disconnected by its person, is
never connected again without a tap.

## Threats and protection

| # | Threat | Protection | Issue |
|---|---|---|---|
| 1 | Listening in the network | TLS 1.3 (SEC-1) | #120 |
| 2 | Answering in place of the Mac or the phone | Both sides check the stored fingerprint (SEC-1) | #120 |
| 3 | Sitting in the middle while pairing | Fingerprint in the code, or digits with a commitment (PAIR-3) | #121 |
| 4 | Using a photo of the code | One use, two minutes, digits that have to be equal on both screens, and an end if the key comes twice (PAIR-1) | #121 |
| 5 | Guessing keys or digits, also by ending an attempt early and trying again | 128 bits, and limits for attempts on both sides (SEC-5) | #121 |
| 6 | Making somebody tap "Allow" out of habit | Only while the code is on the screen, never the default button, and one question at a time | #127, #139 |
| 7 | Coming back after being removed | The saved entry is deleted first, then the open connection ends and the other side is told why, then the key is forgotten (SEC-4) | #121, #128 |
| 8 | Messages that crash the reader or fill the memory | Limits before memory is taken, no recursion without a limit, and random tests (SEC-5, WIFI-5) | #119 |
| 9 | Many connections, or slow ones that never finish | Limits for number and time, before and after the handshake (SEC-5) | #120 |
| 10 | Paths that lead out of the shared folders | Names are checked on both sides, and each folder is opened one step at a time without following links (WIFI-6) | #114, #122 |
| 11 | A Mac that asks for more than the person shares | The phone checks every request against Android's current permission (SHR-1) | #122, #132 |
| 12 | A phone that sends wrong names, sizes or contents | Same checks as for USB: names, free space, sizes, the mark for files from outside (TRF-13) | #124, #131 |
| 13 | Another app that starts or controls a connection | Services and receivers aren't exported, and the quick settings button needs Android's own permission | #129, #130 |
| 14 | Pictures that attack a decoder | Only the systems' own decoders, with limits for sizes on both sides. The phone sends at most 500,000 bytes, and the Mac decodes at most 1024 pixels in width or height | #134 |
| 15 | Recognising a person in other networks | A new random name with each start and network (SEC-3). The phone shows its key only to a Mac that it knows. The key of the Mac stays the same, see below | #120, #125 |
| 16 | Names of files in logs, notifications or on the locked screen | They aren't logged, and the notification hides them on the locked screen | #129 |
| 17 | A connection the person forgot | A permanent notification with Stop, and only the phone starts a connection (AND-8) | #129 |
| 18 | A library with a weakness | Exact versions, few libraries, and a check for advisories with every change and, on `main`, every day | #120 |
| 19 | A changed app from somewhere else | Signed releases with checksums | #143 |
| 20 | A code that leads to a stranger's Mac | The phone asks before it sends the key, and only the scanner in the app reads codes | #121, #128 |
| 21 | A connection that slips through while its device is being removed | One lock for checking, registering and removing | #121 |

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
