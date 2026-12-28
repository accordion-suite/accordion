# 44. The mail engine

- **Status:** Accepted
- **Date:** December 13, 2026

## Context

Mail is the last of the four modules planned for 1.0. The spec asks for a web client with threads, labels, search, snooze, and scheduled send, custom domains with guided DNS setup, spam filtering, rules, any IMAP client, and a mode that fetches from and sends through an existing provider. It names the engine as open: "Evaluate Stalwart (Rust; SMTP, IMAP, JMAP) against Postfix + Dovecot."

Earlier decisions settle where it goes:

- **The protocol engine is a separate, sandboxed process,** since it reads whatever the internet sends. The Mail module runs inside the server and handles the web client, settings, and DNS setup ([decision 1](0001-where-core-services-run.md)).
- **Mail apps sign in with app passwords,** never the account password, and the engine asks the server about them ([decision 3](0003-sessions-and-tokens.md)).
- **The server's certificate** works for IMAP and SMTP too ([decision 5](0005-server-name-and-certificates.md)).
- **Backups** take a folder the module names ([decision 8](0008-backups.md)).

Home internet is the hard part. Many providers block port 25, home addresses sit on blocklists, and a home's reverse name belongs to the provider. Checked on December 13, 2026, the developer's server can reach other mail servers on port 25, but its address's reverse name is a generic one from the provider, which many mail servers mark down. Whether mail can come in on port 25 hasn't been tried.

## Decision drivers

1. **No lost mail.** A message Accordion accepts is stored, backed up, and delivered once.
2. **Works with the apps people have:** Thunderbird, Apple Mail, and Android's mail apps.
3. **One install, one sign-in, one backup.** Nobody sets up or signs in to a second product.
4. **Open formats.** The spec says mail is Maildir and IMAP, so leaving is as easy as joining.
5. **No connections Accordion doesn't list** ([decision 11](0011-the-network-page.md)).
6. **Runs on a Raspberry Pi** beside everything else.
7. **One developer.**

## Options

### Option 1: Stalwart, run and hidden by Accordion

Stalwart is one Rust program that speaks SMTP, IMAP, and JMAP, the JSON protocol made for web mail. It reached 1.0 on October 26, 2026, and promises that no 1.x release changes how data is stored. Accordion builds it from source, ships it in the package, and is the only thing that configures it. The Mail module talks to it over JMAP.

Pros:

- **Most of the spec's list exists:** threads, search, delayed sending, rules (Sieve), spam filtering, DKIM, SPF, DMARC, MTA-STS, DANE, a send queue with retries, aliases, and catch-all.
- **Same language and license** as Accordion: Rust and AGPL-3.0. It's been through a security audit.
- **JMAP is made for this.** Threads, labels, search, and live updates come as JSON, so the module stays small, and the phone app gets the protocol the spec names.
- **Accordion can sign people in for it.** Its master sign-in lets a trusted account open another person's mailbox, so Accordion checks the app password and Stalwart never holds one.

Cons:

- **Not Maildir.** Messages sit in its database or as files named by hash, and labels and flags are always in the database. Leaving means IMAP, or an export Accordion writes.
- **A second store to back up,** with rules about order. Keeping messages in the same SQLite database avoids them.
- **It expects the internet.** At first start it downloads its web admin, spam rules, and a daily list of where addresses are. Each has to be turned off or supplied by Accordion.
- **Some features need a paid license,** such as bringing back deleted mail. Accordion can build without that code, but a store made by one kind of build can't be opened by the other, so the choice is for good.
- **It moves fast:** 1.0 to 1.2 took a month. Accordion has to follow its security fixes.
- **A large program:** about 60 MB compressed for a release build, and about 100 MB of memory when idle by its own figures. Neither is measured on our hardware.

### Option 2: Postfix, Dovecot, and Rspamd

The usual Linux mail server, from the distribution's packages.

Pros:

- **The most proven choice,** with security fixes from the distribution.
- **Real Maildir** on disk.

Cons:

- **Three programs to configure as one,** each with its own language. Dovecot 2.4 can't read 2.3's configuration, and the distributions Accordion supports ship both.
- **They belong to the whole computer.** Installing Accordion would take over, or clash with, any mail setup already there.
- **No JMAP.** The web client would go through IMAP, which has no threads or labels as Gmail has them.
- **Several system users and root-started processes,** which is awkward to sandbox and worse in a container.

### Option 3: Accordion's own engine, from Rust libraries

Libraries cover the parts: `mail-parser`, `mail-auth`, `mail-send`, `smtp-proto`, and `imap-codec`, all permissively licensed. Accordion writes the store, the SMTP receiver, the send queue, the IMAP server, and the spam filter.

Pros:

- **Fits exactly:** Maildir on disk, labels in Accordion's database, one search index, one quota, one backup.
- **The smallest program,** and nothing to hide.

Cons:

- **The largest build by far.** An IMAP server alone means years of other apps' quirks, and a spam filter is never finished.
- **Every mistake loses mail** or sends spam, with one developer to find it.
- **It repeats work** that the spec's risk section says to take from proven open-source components.

## Comparison

| Driver | 1: Stalwart | 2: Postfix and Dovecot | 3: Our own |
|---|---|---|---|
| No lost mail | Proven, though 1.0 is new | Most proven | Ours to prove |
| Works with mail apps | Yes | Yes | Only after long testing |
| One install, sign-in, and backup | Yes, with work | Hard | Yes |
| Open formats | IMAP and an export | Maildir | Maildir |
| No unlisted connections | After turning three off | Yes | Yes |
| Raspberry Pi | About 100 MB, to measure | Several processes | Smallest |
| One developer | Least work | More | Far more |

## Decision

**Option 3: Accordion's own engine,** chosen by the developer on December 13, 2026. Fitting one storage, one search, one quota, and one backup, with a real Maildir on disk, is worth the extra work.

Stalwart was the first recommendation, because lost mail is the costliest mistake and its delivery code is already proven. So the plan below orders the work to carry that risk as late and as slowly as possible:

- **Storing never waits on understanding.** A message is saved whole, flushed to disk, and only then read. One that can't be read is still there, whole, to download.
- **The riskiest parts come late.** Mail goes between people on the same server before it goes anywhere else, and IMAP comes after the web client has shaken out the store.
- **Parts come from libraries** wherever a good one exists: `mail-parser` for messages, `mail-auth` for DKIM, SPF, and DMARC, and `imap-codec` for IMAP.

### Storing messages

- **Each message is stored once,** by the hash of its bytes, as Drive stores files ([decision 6](0006-file-storage.md)). It's never changed after. That brings what storage already does: nothing is half-written after a power cut, damage is found and reported, and backups hold contents while they copy. A message sent to five people at home takes the space of one.
- **The message and its record commit together.** Core saves the contents and runs Mail's own statements in one transaction, so there's never a message without contents, or contents nobody knows about.
- **Mail counts toward each person's storage limit,** at its full size. A full account turns new mail away for now, and the sender's server tries again.
- **Labels, flags, and threads are in the database.** Each message has a number in each mailbox it's in, which never changes there, as IMAP needs.

### Mailboxes and labels

A mailbox is a place a message can be, and a message can be in several, as with Gmail's labels. Everyone has Inbox, Drafts, Sent, Archive, Spam, and Trash, and makes labels of their own. A slash nests one label in another, such as `Work/Invoices`. Mail apps see each one as a folder.

- **A message is always in at least one.** Taking it out of its last one puts it in Archive, so nothing disappears without being deleted.
- **Spam and Trash are exclusive.** Moving a message there takes it out of the rest, and Accordion remembers where it was, so moving it back puts it back.

### The Maildir

`storage/mail/<username>/` in the data folder is a Maildir with a folder for each mailbox, in the layout Dovecot and Courier use (Maildir++). Each message in it is a hard link to its stored contents, so a message with three labels shows in three folders and takes no extra space. Its flags are in its file name, as Maildir says.

It's a view, as Drive's plain view is: Accordion writes it and never reads it back, and a change there isn't picked up. Any program that reads Maildir can open it or copy it, so leaving needs no export. Each change to a message is noted in the same transaction as the change, then carried out on disk, so a crash partway leaves only work to repeat. Backups leave the view out, and it's made again after a restore.

### Reading messages

A message is whatever a stranger chose to send, so Accordion reads it in the sandbox ([decision 1](0001-where-core-services-run.md)), as Docs reads Word files. `mail-read` gives back who it's from and to, its subject and dates, what it replies to, the start of its text, and its attachments. The server never parses one itself.

Threads come from what each message says it replies to, with the same subject under any `Re:` or `Fwd:`. When a late message joins two threads, they become one.

### The web client

Chosen by the developer on December 14, 2026:

- **A conversation opens in place of the list,** as in Gmail, so nobody has to learn a new way to read mail.
- **Writing happens in a window over the page,** so another message can be looked up meanwhile. On a phone it fills the screen.
- **Everyone has an address from the start,** made from their username and the server's own name, such as `sam@home.example.com`. An own domain adds a new address later, and old messages can still be answered.
- **Settings for each come later,** as Outlook has them: conversations or single messages, the reading pane beside or below the list, and where writing opens.

It's built in three parts: reading, then writing and delivery between people on the same server, then search, filters, and notifications.

A message's own page never runs inside Accordion's. The sandbox writes its HTML again with only the tags, attributes, and styles that can't run or fetch anything, and the browser shows that in a frame with scripts off. Pictures from the internet aren't loaded, since they tell the sender when and where a message was opened. Step 3 offers them when someone asks.

### Writing and delivering here

Built on December 14, 2026:

- **A draft is a message in Drafts,** so lists, conversations, and the Maildir show it without knowing about drafts. Mail apps will too. A stored message never changes, so each save stores a new one in its place. What the person wrote, and the files they added, are kept beside it, and its message holds only the text, so typing doesn't write a large attachment again and again. An attachment joins the message when it's sent.
- **Nothing is kept until something is written,** and a draft that's emptied again goes. Each save names the version it was made from. If another window saved the draft since, the writer chooses which to keep.
- **Sending commits once.** In one transaction, the whole message goes to Sent, its draft goes, and each person it's for gets a row in a queue. Another transaction puts the message in their Inbox and takes the row away, so a crash anywhere leaves a draft or a sent message, and nobody gets it twice. The queue is the one that will hold mail for other servers in step 3.
- **A full account waits.** Its mail is tried for three days, and the sender's copy says who it hasn't reached. After that, they get a message saying so.
- **Blind copies stay blind.** Only the sender's own copy has the Bcc line.
- **What's quoted is written again by the sandbox,** like a message that's shown, with its styles kept to itself. A quoted message shows under the text and can be left out, but not edited, since a newsletter wouldn't survive it. Pictures from the internet are left out of it too, which step 3 has to settle for mail that's forwarded.
- **Addresses outlive the server's name.** They're written into messages for good, so Mail remembers every name the server has had. A server with no name yet uses `accordion.local`.
- **For now, mail goes only to people on the server.** Other addresses are marked as they're typed, and refused when the message is sent.

### Finding

Built on December 14, 2026:

- **Words are found anywhere in a message:** its subject, who it's from and to, its text, and its attachments' names. What's inside an attachment isn't searched yet.
- **The index is SQLite's, in a file of Mail's own in the cache folder,** as files' text is ([decision 20](0020-search.md)). Core opens it the same way and takes typed words the same way, so a search works alike in every app. It's keyed by message rather than by contents, since people get copies of the same message and each must find only their own. Backups leave it out, and Mail fills it again when it's missing.
- **The index says only which messages have the words.** Where a message is, whether it's read, and when it came are in the main database, so a filter is right even while the index is catching up.
- **A search lists conversations newest first,** like any other list, where their newest matching message is, and shows the words around the match. It looks everywhere but Trash and Spam unless it's told to look there.
- **Filters are chips, not words to learn** such as `from:sam`, as decision 20 chose for Drive. Every list has **Unread**, **Starred**, and **Has an attachment**. The search page adds where to look, who it's from and to, and when it came. They're in the page's address, so going back or a bookmark finds the same messages.
- **Gmail's keyboard shortcuts work,** and can be turned off, since single keys get pressed by accident and by speech input.
- **The bell holds new messages until they're read,** taken out of it, or moved out of Inbox. Mail keeps that with the message, not in the event log ([decision 18](0018-the-event-log.md)), so a deleted message leaves nothing behind. The browser can show new mail as the device's own notifications, once the person allows it.
- **Mail counts in Drive's Storage page,** as a kind of its own beside photos and documents.

Measured with 100,000 messages of 40 to 900 words in one person's mail, on the developer's PC. The spec asks for first results in under 500 ms.

| A page of | Time |
|---|---|
| Inbox, or a filter alone | 3–13 ms |
| A word in 20 messages | 6 ms |
| A word in 1,666 messages | 12 ms |
| Mail from one person, 10,000 messages | 12 ms |
| A word in every message | 60–80 ms |

The first search for a word after a restart took up to 0.7 seconds, while the index was read from disk. The index takes 406 MB. It isn't measured on a Raspberry Pi yet.

The first try at this was far slower. An index added for searching was also usable by the queries that list conversations, and SQLite chose it, so each row went through every message. Those queries now name the index they need.

### Receiving and sending

- **Receiving is a process of its own,** in the sandbox, with no access to anyone's data. It speaks SMTP on port 25, checks SPF, DKIM, and DMARC, and passes the server whole messages and what it found.
- **The server says yes to a sender only after a message is stored,** so a crash means the sender tries again rather than mail lost.
- **Port 25 is off until an admin sets up a domain,** and forwarded by the router as link sharing's port is ([decision 22](0022-link-sharing.md)).
- **Mail goes out directly, and a relay is there to fall back on.** The developer chose this on December 14, 2026, since a relay company can read every message that passes through it. Setup checks that port 25 is open both ways, and that the address has a name that points back to it, which [Google asks of every sender](https://support.google.com/mail/answer/81126). It warns when that name is the provider's generic one, since some servers distrust those. Then the admin sends test messages to accounts elsewhere and says where they landed. When servers refuse the mail, the admin can sign up with a relay and use it for those servers only, or for everything.
- **Accordion can't check whether a home is on a blocklist.** Spamhaus lists home addresses as ones that shouldn't send directly, and its [free lookups refuse addresses with generic names](https://www.spamhaus.org/faqs/dnsbl-usage/). Setup links to [its page](https://check.spamhaus.org/), where an admin can look and, with a static address, ask to be taken off.
- **Outgoing mail waits in a queue in the database,** with retries over several days, and the sender is told if it never gets through.

Also chosen by the developer on December 14, 2026, for mail from outside:

- **Mail that fails the sender checks goes to Spam with a warning,** rather than being refused, since forwarding and mailing lists break those checks for real mail. Only mail pretending to be from the server's own domain is refused.
- **The spam filter learns from what each person marks,** on the server, and asks no blocklist. A blocklist can be added later, off at first.
- **Pictures from the internet stay hidden until someone asks for them.** Then the server fetches them, so the sender sees the server's address and not the reader's device.

It's built in four parts: sending, with domains, records, keys, and addresses; receiving; spam and pictures; then the relay, stricter encryption between servers, and reports about fakes.

### Sending from your own domain

Built on December 14, 2026, as the first of those parts:

- **An admin sets up a domain in Settings, under Mail,** in four steps: its name, whether mail gets out, its records, and everyone's address. Nothing about the domain's mail changes until they choose **Change records**, and leaving partway keeps what's done.
- **Accordion changes only its own part of the records.** It adds this server to the SPF record that's there, adds its key, and adds a DMARC record only if there's none. Removing the domain takes out what it added. When the server's DNS token can't change the domain, the page shows the records to copy.
- **Nobody sends from a domain until other servers see its records.** Accordion asks the domain's own name servers, since others can keep an old answer for hours.
- **The mail server has a name of its own,** `mail.` and the server's name, which Accordion keeps pointed at the public address. That makes the address public, as it is for any mail server.
- **Each domain has its own key,** kept in the database and its backups. Its name in DNS is random, so two servers can send for one domain.
- **Everyone gets an address at every domain:** their username, until an admin changes it. Someone's earlier address goes on reaching them until somebody else gets it.
- **People at the domain who aren't on this server get their mail where they always have,** until the domain's mail comes here.
- **Accordion speaks SMTP itself,** in about 500 lines. `mail-send` gives up on everyone a message is for when one address is refused, and has no limit on how long a server's answer can be.
- **Encryption is used whenever the other server offers it,** without checking its certificate, as mail servers generally do. Refusing a bad one would mean sending in the clear instead. Domains that ask for more get it, as [the fourth part](#the-relay-stricter-encryption-and-reports) describes.
- **A message can arrive twice, but not go missing.** If the connection breaks after a server took a message and before it said so, Accordion sends it again.
- **A refusal comes back as a message in the sender's Inbox,** with what the other server said. One that asks to wait gets it again for four days, and the conversation says so meanwhile.
- **Tests say what a server did, and a person says where it landed.** Nothing tells a sender that a message went to spam.

Modules ask the server for lookups, records, and connections rather than making their own. That keeps the Network page's list complete, and lets tests stand in for the internet.

### Receiving mail from other servers

Built on December 15, 2026, as the second of those parts:

- **The server listens on port 25 once there's a domain,** and asks the router to forward it, as it does for link sharing. The server holds each connection, and hands what's on it to a receiver in the sandbox, one for each connection, which speaks SMTP. The receiver's standard input is a local socket to the server, so `Thumbnails::run_connected` runs it with no change to the sandbox.
- **Encryption stays with the server.** When the other server asks for STARTTLS, the receiver says so, and the server starts TLS with its own certificate, so the key never reaches the sandbox. Anything sent after STARTTLS and before encryption ends the connection, since someone in between could have added it.
- **A message ends only at a dot after a CRLF.** A lone line feed can't end one message and start another (SMTP smuggling).
- **The receiver checks SPF, DKIM, and DMARC** with `mail-auth`, and every lookup it makes goes to the server through the socket. Its own resolver has nowhere to ask. The server looks up the other server's name before the receiver starts.
- **The checks decide where a message goes.** One that passes, or whose domain says nothing either way, goes to the Inbox. One that fails a domain's DMARC policy of `quarantine` or `reject`, or its SPF with no signature from the domain, goes to Spam, with a warning when it's opened. **Not spam** puts it in the Inbox. A policy of `none` only watches, so failing it changes nothing. One that says it's from one of this server's domains, and fails, is refused.
- **The other server hears "taken" only after every copy is kept.** Each copy's ID comes from whose it is and the message's bytes, so a message sent again after a broken connection is kept once. When someone's storage is full, the other server is told to try again later, which it does for days.
- **Mail for `postmaster@` and `abuse@`** at any of the server's domains goes to its owner, as other servers expect.
- **Mail for addresses nobody here has** is refused once the domain's mail comes here. Until then it's refused as not this server's, since the server never passes mail on.
- **A test address shows that mail gets in** before anything changes: an admin sends a message from elsewhere to `test-…@mail.` and the server's name, which needs only the address record the server already keeps. It works for an hour, and the page says when the message came, whether it passed the checks, and whether it was encrypted.
- **Changing the MX records comes last, and waits for the test.** Where the server's DNS token can change the domain, **Receive mail here** does it and keeps the old records, which go back when the admin stops receiving or removes the domain. Elsewhere the page shows the record, and checks it with the domain's own name servers.
- **At most 10 connections at once, and 3 from one address.** A connection lasts at most 30 minutes, the other server can be quiet for 10, and a message can be up to 50 MB.

`ACCORDION_MAIL_LISTEN` listens elsewhere, such as `127.0.0.1:2525`, for trying Mail without root. The router isn't asked to forward that port.

### Spam and pictures

Built on December 15, 2026, as the third of those parts:

- **Each person's filter learns from what they mark,** on the server, and asks nobody else. The receiver in the sandbox reads a message's words as it arrives: its subject, who it's from, where its links go, its files' kinds, and its text. It passes them to the server as numbers, the start of each word's SHA-256, which stay with the message.
- **It works out how likely a message is to be spam** as SpamBayes and bogofilter do: Gary Robinson's way of weighing each word by how often it was in spam and in good mail, with Fisher's way of putting the most telling 150 together. A message goes to Spam at 0.9 or more, since good mail in Spam is worse than spam in the Inbox.
- **Report spam teaches it spam, and Not spam teaches it good mail,** as does mail someone read and kept for a week. Marking a message again changes what it learned rather than adding to it, and undoing a mark takes the lesson back. It acts only once it has learned from 10 spam messages and 20 good ones.
- **Mail from someone the person has written to, that passed the checks, is never the filter's to move.** One it moves says so when it's opened: "This looks like messages you marked as spam." Each person can start their filter over in Settings, under **Mail** > **Spam and pictures**.
- **Pictures from the internet wait until someone asks,** and the page says how many there are. **Show pictures** asks for the page again with each picture's address replaced by its place in the message, so the browser only asks this server, and the server fetches only addresses the reader's own message has. Showing them still tells the sender the message was opened, and the bar says so.
- **Fetching reaches only the public internet.** The server looks up the name itself, connects only to public addresses that aren't its own, checks every redirect the same way, uses only ports 80 and 443, and sends no cookies or referrer. What comes back is shown only if it starts like a PNG, JPEG, GIF, WebP, AVIF, or BMP picture, with a policy that runs nothing. The server keeps pictures it fetched for an hour, so opening a message again doesn't fetch them again.
- **Always from this sender** keeps the sender on the person's list, which Settings shows. It doesn't apply to mail that failed the checks, since someone could be pretending to be the sender, or to mail in Spam.
- **A forward keeps the pictures where they are,** since the person it goes to decides for themselves. An answer leaves them out of the quote.

### The relay, stricter encryption, and reports

Built on December 15, 2026, as the last of those parts. The developer said the same day that Mail should be on by default, so an update turns it on for servers that never chose. Nothing reaches the internet until an admin adds a domain.

- **Each domain can have a relay,** set up in its **Sending** step: SMTP2GO or Amazon SES with their settings filled in, or another one. The admin chooses whether it takes mail for servers that refuse mail from here, or all mail outside. Mail still goes directly unless they choose otherwise.
- **A relay gets the password only over encryption it has to prove.** Accordion asks for STARTTLS, or starts encrypted on port 465, and goes on only with a certificate an authority the computer trusts vouches for, for the relay's name. A relay that offers no encryption, or shows any other certificate, gets nothing. Saving a relay signs in to it first, so a wrong password shows at once.
- **A server that turns this one away is passed by.** An answer about policy or where mail comes from (status 4.7.x or 5.7.x), or one that names a blocklist, sends that address's copy through the relay at once. The domain's mail to that server's domain then goes through the relay for 30 days, and the **Sending** step lists those domains, each with what its server said and a button to try directly again. An answer about the address itself, such as 5.1.1, still comes back to the sender.
- **When the relay itself fails,** such as when it refuses the password, mail waits rather than coming back, and the domain's card says why, so an admin can fix it within the four days. The sender's page says the relay didn't take it.
- **A relay that sends from its own servers may need a line in SPF,** such as `include:spf.smtp2go.com`. Accordion adds it to the record beside this server, and takes out one it added for an earlier relay. Messages stay signed with the domain's own key, which relays pass on unchanged, so DMARC passes through it either way.
- **A domain's MTA-STS policy is kept to** (RFC 8461). Before mail goes to a domain, Accordion looks for its `_mta-sts` TXT record and fetches the policy it names over HTTPS, as it is, without following redirects (`Internet::fetch_exactly`). A policy of `enforce` sends mail only to the servers it names, over encryption with a certificate an authority vouches for. Otherwise the mail waits. A policy is kept for as long as it says, so someone who hides the TXT record later can't switch it off. One of `testing` changes nothing, since Accordion sends no reports.
- **A domain whose DNS is signed can name its servers' certificates** in TLSA records (DANE, RFC 7672). The gateway's `Lookups::dane` checks the signatures itself, from the root's key, and counts the records only when the domain's MX records, the server's address, and the TLSA records are all signed. Then the server has to offer encryption, with a certificate that matches a record: DANE-EE names the certificate or its key, and DANE-TA the authority that signed it, for the server's name. A signature that doesn't check out may be someone in between, so the mail waits. DANE counts before MTA-STS.
- **DANE needs DNS servers that pass signatures on.** Many home routers, and the forwarder WSL uses, don't, which would make every signed name look forged. Accordion checks that a signed lookup of the root zone works before it uses any, tries again hourly, and otherwise sends as for an unsigned domain. On the developer's PC, a lookup through Cloudflare's 1.1.1.1 found six DANE-EE records for posteo.de's servers, none for Gmail's, and refused `dnssec-failed.org`.
- **Encryption for mail to this server stays as it is.** It offers STARTTLS with the server's certificate. Publishing an MTA-STS policy of its own would need `mta-sts.` and the domain served over HTTPS from outside, and DANE needs the domain's DNS signed, so both wait for a later decision.
- **Reports about fakes come once a domain's mail comes here.** Its DMARC record then asks for reports at `dmarc-reports@` the domain, beside any other place it names, and stops when its mail goes elsewhere. Before that, they'd go to whoever has the domain's mail. Nobody can have that address.
- **Reports are read in the sandbox** (`mail-report`): zip, gzip, or plain XML, up to 32 MB unpacked, with element names read without their namespace for DMARC's next version. Only reports that pass the sender checks are kept, so nobody can fill the page by pretending to be Google, and one sent again counts once. They go to nobody's Inbox.
- **The last 30 days of reports are summed up** on the domain's **Reports** page, by the address mail came from: how many messages, how many passed, who saw them, and which address is this server. Mail that failed and came from elsewhere comes first, since it's someone pretending to be the domain, or a service that sends for it and isn't in its records yet. Accordion sends no reports of its own, which would tell others who wrote to people here.

### Moving from Gmail

The developer chose on December 17, 2026: Takeout's mail first, then fetching from an account; fetching over IMAP with an app password; fetching that goes on until it's turned off; and categories of Accordion's own.

- **Takeout's mail** comes through the **Import from Google** page, as Keep's notes and Drive's files do ([decision 34](0034-importing-from-google-takeout.md)). Gmail exports one `.mbox` file with every message, which can be tens of gigabytes, so core lets a product leave a file in the archive (`Product::streams`) and run its own command on it in the sandbox (`Importing::stream`), talking to the server through its standard input. Mail's command, `mail-mbox`, splits the file into messages and reads each, with Gmail's labels (`X-Gmail-Labels`) and conversation (`X-GM-THRID`). The server keeps them a batch at a time (`Storage::store_many_for`), which flushes up to 500 messages or 32 MB to disk at once: 20,000 messages took 7 seconds on the developer's PC, against 41 ms each one at a time. An item that takes a while shows how far through it the import is, and stops where it is when the server stops or the person cancels.
- **Gmail's labels become Mail's.** Inbox, Sent, Spam, and Trash are Mail's own, and mail out of Inbox is in Archive, except what the person sent, which stays only in Sent, as Mail keeps it. Starred and unread stay as they were. The person's labels come over nested as they were, and one with the name of a mailbox everyone has gets "(Gmail)" after it. Drafts come over as a label, **Drafts from Gmail**, since they're whole messages rather than drafts Mail can go on writing, and chats as **Chats**. Gmail's Important marker has nothing like it in Mail, and is left out.
- **Conversations follow Gmail's,** through a thread ID worked out from Gmail's, so a message brought later joins the ones brought before, even with no `References` header. Mail's own threading still joins messages that reply to each other.
- **Each message comes over once.** Mail remembers Gmail's ID for each message it brings (`mail_imported`), so a newer export, an import stopped partway, or fetching from the account later brings only what isn't here, and a message deleted here doesn't come back.
- **Categories are Accordion's own,** shown as Gmail shows them: tabs over the Inbox (Primary, Promotions, Social, Updates, and Forums), each with how many conversations have new mail. Each person turns tabs on and off in **Settings** > **Inbox**; mail for a tab that's off shows in Primary, and with none on, the Inbox is one list. A message keeps its tab (`mail_messages.category`, none for Primary), and a conversation is in the tab of its newest message in the Inbox. With tabs, the Inbox's count and the bell are Primary's alone, as in Gmail.
- **New mail is sorted on the server,** as it arrives, in this order: a sender the person chose a tab for (**Always for this sender** after moving a conversation, up to 1,000 senders); someone they've written to, whose mail passed the checks, in Primary; their own sorter, once it's learned at least 10 messages of Primary and 5 of another tab and is at least 80% sure; and otherwise what the headers say (a discussion list is Forums, a social network's domain Social, mail that can be left in one click Promotions, and other bulk or machine-sent mail Updates). The sorter is naive Bayes over the first 150 of the words the spam filter reads, which now include what the headers say of how a message was sent. It learns from Gmail's categories as mail comes over (up to 2,000 messages of each, not counting what the person sent, Spam, or Trash), from every conversation the person moves to another tab (undoing forgets it), and from mail read and kept for a week where it was sorted. The list of social networks is short and fixed; nothing is looked up elsewhere. Reading the words added about 10% to an import: 20,000 messages took 8 seconds.
- **Fetching from an account** uses IMAP with an app password, which Gmail gives accounts with 2-Step Verification, and which Yahoo, iCloud, Fastmail, and most others also offer. Outlook.com allows only Google-like sign-in (OAuth), which would make every server owner register an app with the provider, and Gmail's full mail access needs Google's yearly security review too. Fetching goes on, every few minutes, until the person turns it off, so mail sent to the old address keeps coming during the move, with its labels. The app password stays on the server until then, in Mail's tables, as a relay's password does: it opens only that account, and the person can revoke it there at any time.

### Your other accounts

On December 17, 2026, the developer asked for Accordion Mail to work as a mail client for their other addresses too, not only to move from them, and chose:

- **Mail is copied to Accordion,** as Gmail's "Check mail from other accounts" does, not synced both ways. Accordion fetches each account's new mail over IMAP with an app password, every few minutes, until the person removes the account, so search, spam, backups, and the Maildir cover it. What the person does in Accordion stays in Accordion.
- **Separate inboxes.** Each account has its own Inbox in the sidebar, apart from the person's Accordion mail, as in Outlook or Thunderbird.
- **Replies go through that provider.** Mail written from one of these addresses is sent through the account's own SMTP server with the same app password, so it passes the checks that stop forged mail and is in its Sent folder there too.
- **Outlook.com and Hotmail are left out for now,** since Microsoft accepts only its own sign-in (OAuth) from other apps. Gmail, Yahoo, iCloud, Fastmail, and most others give app passwords.

This replaces the fetching described under **Moving from Gmail**: moving brings mail into the person's own Inbox through Takeout, and an account added later keeps its own. A message brought both ways is kept once, where it came first.

Built December 17, 2026:

- **Adding an account** asks for the address and an app password. Accordion knows the big services' servers (Gmail, Yahoo Mail, AOL, iCloud, Fastmail, Zoho), and those of a domain that's with one of them by its MX records; for others it guesses `imap.` and `smtp.` the domain, and the person can change them. Outlook.com and Proton Mail are refused with why. An account is added only once both servers let Accordion in, over encryption with a certificate valid for their names, so a typo or a pretender never gets the password.
- **Mail's own IMAP client** (`src/imap.rs`) does only what fetching needs. It runs in the server, as the SMTP client does, and looks at nothing in a message but its Message-ID header: each is kept whole and read by the reader in the sandbox like any other. Answers have limits on their size and time.
- **Mail is copied newest first,** a few minutes at a time, so recent mail shows soon and new mail isn't held up by a large mailbox. Each folder remembers its UIDs, so a restart or a stopped look picks up where it was. INBOX goes to the account's Inbox, Sent to Sent, an archive folder to Archive, and other folders become labels; drafts, spam, and trash stay there. Gmail is fetched from its All Mail, with its labels, conversations, and IDs, as Takeout's mail is. New mail rings the bell; mail that was already there doesn't.
- **An account's Inbox** is a mailbox like a label, which the sidebar shows under the person's own Inbox, with its own count. Archive takes mail out of it, **Move to Inbox** takes mail back to the Inbox it came from, and it can't be renamed or deleted while the account is there. Removing the account keeps its mail, and the Inbox becomes a label with the address as its name.
- **Mail written from an account's address** goes through its SMTP server with the same password, to everyone at once, so the account's Sent folder has one copy. Gmail keeps that copy itself; for other services Accordion adds it to the Sent folder over IMAP. Its Message-ID is noted, so the copy isn't brought back here. An answer to mail that came through an account goes from that address unless the person chooses another.

### Sending later and signatures

The first part of step 5, built December 17, 2026, at the developer's go-ahead:

- **A message that waits stays a draft** with the time it goes, so a crash, a restart, or a closed browser loses nothing. When it's due, the server makes it from what the draft says then and sends it as **Send** does, so its date is when it went.
- **Undo send.** After **Send**, a message waits 10 seconds by default (5, 10, 20, or 30, or off, in **Settings** > **Writing**), out of every list, while a notice offers **Undo**. Undoing makes it a draft again and opens it. The wait is on the server, so it goes even if the page closes.
- **Schedule send** offers tomorrow morning (8:00 AM), tomorrow afternoon (1:00 PM), Monday morning, or a date and time of the person's own, in the next year. Waiting messages show in **Scheduled**, which the sidebar has while there are any, soonest first. **Cancel send** makes one a draft again. One can't be changed or sent sooner without canceling it first, and Trash or Spam stops it for good, even if it comes back.
- **When a waiting message can't go,** such as when the message it quotes was deleted, it's a draft again with why, and a message in the person's Inbox says so. A problem on the server's side is tried twice more, 5 and 10 minutes later, first.
- **Signatures** are plain text, one for the person's own address and one for each account elsewhere. The compose window shows the one for the From address under the text, where **×** leaves it out of that message. The server adds it when the message goes, between the text and what it quotes, as Gmail does. New messages are signed, and answers too unless the person turns that off.

### Snooze

The second part of step 5, built December 18, 2026, at the developer's go-ahead, as Gmail's Snooze works:

- **Snooze** offers later today (6:00 PM, until 5:00 PM), tomorrow (8:00 AM), this weekend (Saturday at 8:00 AM, from Monday to Thursday), next week (Monday at 8:00 AM, unless that's tomorrow), or a date and time of the person's own, in the next year. It's on the toolbar, a row's buttons, menus, and the **B** key.
- **A snoozed conversation is in Snoozed,** a mailbox everyone has, out of its Inbox or Archive. Mail apps see it as a folder, as Fastmail's snooze does, rather than an Inbox message that a web page hides. Labels stay, so it still shows in its labels, in Sent, and in search, with the time it comes back in place of its date.
- **When it's due,** it goes back to the Inbox each message came to (an account's own, for mail fetched from one), with the newest at the top, unread, and in the bell.
- **A new message in it brings it back at once.** So does moving it to the Inbox (**Unsnooze**), archiving it, or putting it in Trash or Spam, from where it comes back to the Inbox rather than to a snooze that may be over. Snoozing a snoozed conversation changes its time.
- **Existing accounts get the Snoozed mailbox when Mail updates.** SQLite can't change a table's CHECK, and making the mailbox table again would delete every message's place with it, so the update loosens the CHECK as SQLite's documentation describes. A label already called Snoozed keeps its name.

### Aliases, groups' addresses, and catch-alls

The third part of step 5, built December 19, 2026, with the developer's three choices (each as recommended):

- **People add their own aliases** in **Settings** > **Addresses**, up to 20 each, at any domain that's on, as Fastmail lets them. Admins add or remove anyone's from the domain's **Aliases** page. An alias reaches its person, they can send from it, and an answer to mail that came to it goes from it. It shares their signature.
- **A group can have an address,** such as `family@`, using the groups admins already make (decision 35). Everyone in the group gets the message, as they are when it arrives, but an account that's turned off, and the sender when it's from someone here, who has it in Sent. Members answer from their own address. A group's address goes when its group does.
- **A domain's catch-all is off until an admin chooses someone,** since it draws spam. Mail to an address nobody has at the domain then reaches that person, once the domain's mail comes here, and they can answer from the address it came to. It never takes an address someone or a group has.
- **Anything after a + reaches whoever has what's before it,** so `sam+shop@` is Sam's, as at Gmail and Fastmail. Names people get can't have a +, so it's never someone else's.
- **An alias is never anyone's address,** even one they had before, and a new person whose username is an alias gets a number after it. Mail never changes hands without someone choosing it.

### Rules and how Mail looks

The last part of step 5, built December 19, 2026, with the developer's three choices (each as recommended):

- **Rules run in an order each person sets, as in Outlook,** and a rule can stop the ones after it. Gmail's filters all apply at once, in no order, so two can work against each other.
- **A rule says which messages it's for in the words search takes:** who it's from or to (several, separated by commas, any of which will do), its subject, words it has, words it doesn't, and whether it has an attachment. It asks them of the same columns as the search index, so a rule finds what a search with those words would, whole words only. New mail is asked through an index of that one message, made as the real one is, since the real one catches up a moment later.
- **What a rule does:** never send it to Spam (mail that failed the sender checks stays there), add a label, move it to a tab, archive it, mark it read, star it, move it to Trash, or forward it.
- **Rules run on the server as mail arrives,** from other servers, from people here, from accounts elsewhere, and what someone sends themselves, once the sandbox has read who it's from. Mail Takeout brings is left alone. The bell rings after the rules, so a message a rule archived or marked read doesn't ring it, and rules never make one ring that wouldn't have.
- **Run now** puts one rule to the mail already there, apart from Trash, Spam, drafts, and what's only in Sent. It never forwards, and it can be undone like a change in a list.
- **A rule can forward anywhere, once the address confirms,** as Gmail asks: an address on another server gets a nine-digit code, from the person's own address, which someone enters in **Settings** > **Rules** within a week, with five tries. Someone on this server needs no code. A forward is the message as it came, sent from the person's own address, so the other server sees where it came from and its sender's signature still holds. Mail in Spam, or that failed the checks, is never forwarded, which keeps spam from harming the server's name with other providers, and each message goes to each address once, so one that comes back stops there.
- **How Mail looks is kept on each person's account,** so every browser follows: conversations or single messages, the reading pane off, on the right, or below the list, and whether writing opens in a window or full size. Phones and narrow windows open messages in place of the list. A search, or a list narrowed by a filter, shows conversations either way. Beside a pane on the right, rows take two lines and leave out the buttons over their end, which would cover the subject.

### Mail apps

The server speaks IMAP and takes mail to send, on ports 993 and 465, with its own certificate and mail app passwords ([decision 3](0003-sessions-and-tokens.md)), so Thunderbird, Apple Mail, and phones' own mail apps read and send Accordion mail. A design page set out four choices (https://claude.ai/artifact/9dLNT9a229NULbwZe66BX4). On December 25, 2026, the developer took three as recommended and left the fourth open:

- **Labels become folders, and deleting follows Gmail.** Inbox, Drafts, Sent, Archive, Spam, and Trash are folders marked as special (SPECIAL-USE), so each app uses its own names and icons. A label is a folder, nested at its slashes, and a message with two labels shows in both. Snoozed and each other account's Inbox are folders too. Inbox tabs aren't: everything is in the Inbox, as Gmail's IMAP does, and scheduled messages aren't shown, as they're out of Drafts on the web. Moving takes a message out of one folder and into another; into Trash or Spam does what Mail's Trash and **Report spam** do. Copying adds a label. Deleting in Trash or Spam deletes for good; deleting elsewhere takes the message out of that folder only, and one left in no folder goes to Archive. A message in nothing but Archive goes to Trash instead, as Gmail's All Mail does, and a draft in nothing but Drafts is deleted, as on the web. Read, starred, and answered follow both ways at once. **There's no All Mail folder,** since it makes apps download every message twice. It can come later as a setting.
- **Mail sent from an app goes at once, and Sent keeps one copy.** It goes through Mail's outgoing queue, as the web's does, so rules, the relay, other accounts' providers, and who it hasn't reached all work the same, with no undo delay, since an app can't show **Undo**. Its From must be the person's: their address, an alias, a catch-all address they get, or another account's address, which goes through that provider. Mail keeps the sent copy itself, so a copy the app saves to Sent whose Message-ID matches one Mail sent in the last day is dropped, as Gmail does. Drafts move both ways: an app's draft shows in the web's Drafts, and opening it there makes a web draft that replaces it.
- **Each connection runs in a sandboxed process,** as incoming mail does: `mail-imap` speaks IMAP in the sandbox with `imap-codec`, and asks the server over a socket for everything. The server checks the app password, decides what the person may see, and makes every change. Phones keep a connection open to hear new mail (IDLE), so a home may hold dozens; their memory gets measured on a Raspberry Pi, and if it's too much, connections share a process per person.
- **Away from home is left open** (see **Open questions**). Mail apps are built for the home network first. Opening ports 993 and 465 under a hidden name is a workaround until a phone tunnel exists, and the spec opens no ports by default, so it waits. When the phone app is started, its tunnel comes first, as the desktop app's did, and carries mail apps, the browser, and every app away from home.

The server speaks IMAP4rev1 with IDLE, CONDSTORE and QRESYNC, SPECIAL-USE, CHILDREN, LITERAL+, SASL-IR, ENABLE, NAMESPACE, UNSELECT, ID, MOVE, and UIDPLUS. IMAP4rev2 and ESEARCH wait, since `imap-codec` doesn't read ESEARCH's options yet. Sending is on port 465 with encryption from the start, and on 587 with STARTTLS for apps that offer only that. None of these ports is forwarded by the router.

**Set up a mail app** in Mail's settings makes a mail app password named after the device and hands it over in the right form:

- **iPhone, iPad, and Mac:** a configuration profile signed with the server's certificate, with the password inside. On a computer, a QR code opens it on the phone, through a link that works once, for 15 minutes.
- **Thunderbird:** finds everything from the address, since Accordion serves Thunderbird's autoconfig file and adds an `autoconfig` record through the DNS host's token.
- **Android and others:** SRV records for IMAP and sending (RFC 6186), and the server, ports, username, and password shown to copy. Outlook gets the settings to copy, since it needs Microsoft's Autodiscover.

People sign in with their username or their full address. Five parts, each tried in Thunderbird and an Android mail app:

1. **Reading:** sign-in, folders, opening messages, search through Mail's index, flags, IDLE, and quick catch-up.
2. **Changing:** move, copy, delete, and saving into folders by the rules above, drafts both ways, and live updates between apps and the web.
3. **Sending:** ports 465 and 587, From checks, the outgoing queue, and one copy in Sent.
4. **Setup:** the settings card, Apple profiles, Thunderbird's autoconfig, and SRV records.
5. **Away from home,** if it's chosen.

Part 1, **Reading**, built December 25, 2026:

- **The server listens on port 993** once it has a name and its certificate, encrypting each connection before Mail sees it, and doesn't ask the router to forward it. `ACCORDION_IMAP_LISTEN` listens elsewhere for trying it without root. Mail takes connections while it's on: 200 at once, 30 from one address.
- **`mail-imap` speaks IMAP in the sandbox,** one process for each connection, with `imap-codec` 2.0's alpha, pinned, reading each command. It knows the open folder's UIDs, flags, and modseqs, and reads each message's bytes to answer for its envelope, structure, and parts, so the server never parses a message for IMAP. An envelope or the header alone fetches only the header from storage.
- **Signing in** takes a username or any address of the person's, and only a mail app password. An address that gets one wrong 20 times in an hour can't sign in for the rest of it, and each wrong one waits 2 seconds. A connection checks its password every 5 minutes, so deleting it ends the apps that use it.
- **Every question names a folder,** and the server checks it's the person's before anything else, so `mail-imap` can't reach anyone else's mail, even if a message took it over.
- **Searches** for words (FROM, TO, CC, BCC, SUBJECT, BODY, TEXT) ask Mail's index, so they find whole words, as Mail's search does, rather than any part of one, and miss messages the index hasn't read yet. Flags, sizes, dates, and UIDs come from the folder. HEADER and the SENT dates read each message's header, for folders of up to 20,000 messages.
- **Flags** follow both ways at once. Reading a body without PEEK marks it seen. A conditional change (UNCHANGEDSINCE) leaves alone what changed since, and says which.
- **What leaves a folder is remembered,** by a trigger on every way a message leaves one, with the account's modseq at the time, so an app coming back with QRESYNC hears what went while it was away. A message waiting to be sent counts as gone from Drafts.
- **Changes reach waiting apps at once:** each change to someone's mail tells their connections, which ask what changed since they last looked. A message that left is told after a FETCH, STORE, or SEARCH by number, never during one.

Part 2, **Changing**, built December 25, 2026:

- **Moving and copying** follow Mail's rules: a copy adds a label, a move takes the message out of the folder it was in, and into Trash or Spam takes it out of everything else. Into Spam, and out of it, teaches the spam filter, as **Report spam** and **Not spam** do. Snoozed and Drafts take nothing moved in, since snoozing needs a time and only drafts belong in Drafts. Each answer gives the new UIDs (COPYUID), and a move tells the app at once which messages left.
- **`\Deleted` is kept in the folder,** not on the message, so a message marked in one label isn't marked in another. EXPUNGE, UID EXPUNGE, and CLOSE take what's marked out by the rules in the first choice above.
- **Saving a message** (APPEND) keeps it in the folder with its flags and date, for up to 64 MB, counted against the person's storage. A copy saved to Sent whose Message-ID matches one Mail sent in the last day answers with the copy Mail kept. `mail-imap` reads the Message-ID, since the server never parses a message.
- **Drafts move both ways.** A draft saved by an app shows in the web's Drafts. Opening it there makes a draft of Mail's own in the same conversation, with its recipients, subject, text, pictures where the text showed them, and files; the app's message goes once that's kept. An app that deletes Mail's draft deletes it for good.
- **Folders** are created, renamed, and deleted as labels. Mail's own folders are marked `\NoInferiors`, so nothing goes inside them, and an app that deletes a folder by moving it into Trash deletes it instead. A folder with folders inside it is deleted only once they are.

Part 3, **Sending**, built December 26, 2026:

- **The server listens on ports 465 and 587** beside 993, and the router forwards neither. On 465 it encrypts each connection before Mail sees it, as on 993. On 587 it hands Mail the connection as it is, with a way to start encryption, and Mail starts it when the app asks (STARTTLS). `ACCORDION_SMTPS_LISTEN` and `ACCORDION_SUBMISSION_LISTEN` listen elsewhere for trying it without root. The connections count toward the same 200 at once, and 30 from one address, as IMAP's.
- **The receiver speaks SMTP for apps too.** `mail-receive` in the sandbox has a submission mode: it offers signing in (AUTH PLAIN and LOGIN) only once the connection is encrypted, takes nothing before it, and doesn't check where a message comes from, since the server sends it. A message still ends only at a dot after a CRLF. Wrong passwords count with IMAP's, so an address that gets 20 wrong in an hour stops for the rest of it, on either.
- **Each message goes at once,** through the queue the web uses, with no time to undo it. The server reads it in the sandbox, as it reads one sent from the web, and checks its From: one address, which is the person's own, an alias, a catch-all address they get, or an account elsewhere, which sends it through that provider. The addresses the app names go where the web's would, including anyone in Bcc, whose header never leaves. A message without a Message-ID or a date gets them. The password is checked again before each address and message, so deleting it stops an app that's still connected.
- **Sent keeps one copy.** Mail keeps it, read, as it does for the web, and part 2 drops the copy the app saves to Sent after, by its Message-ID.

Part 4, **Setup**, built December 26, 2026:

- **Mail apps** in Mail's settings makes a mail app password for each device, named after it, and hands it over in the form the device takes. Making one asks for the account password again if the last sign-in was more than 15 minutes ago, as other app passwords do. The page lists them, with **Remove**, and shows the settings for apps that ask.
- **Apple devices get a configuration profile** with the address, the server, ports 993 and 465, and the password. The server signs it with its own certificate (CMS, RFC 5652), through rustls, so the key stays where it is. If signing fails, the profile goes unsigned, which Apple's devices install anyway, marked as not verified. On an Apple device, **Download the profile** opens it. On a computer, a QR code opens a link that works once, within 15 minutes. The link holds a password, so its token is about 100 bits, and the profile is kept only in memory.
- **Thunderbird finds the rest from the address.** It doesn't read SRV records for mail (its bug 342242 is still open), so it looks for `https://autoconfig.{domain}/mail/config-v1.1.xml`. Mail points `autoconfig.{domain}` at the server with a CNAME record, and the server gets a certificate for those names apart from its own, so a failure there never touches the server's certificate. The server answers for those names only with Mail's file, whose username is `%EMAILADDRESS%`, so it names no one. **Server health** shows how that certificate is doing, as **Mail app setup**. Since mail works without it and people can still enter the settings, it's never more than a warning, even once expired.
- **SRV records** (`_imaps._tcp`, `_submissions._tcp`, and `_submission._tcp`, RFC 6186 and RFC 8314) point other apps that look for them, such as GNOME's and KDE's, at the server.
- **Which names get records:** the server's own name, and each domain whose mail comes here, where the DNS host's token can change them. They're added with **Receive mail here** and at each start, and taken out with **Stop receiving here** or when the domain goes, but only where they point here, so another provider's stay. A domain whose records are kept by hand gets the settings to copy.
- **Everything else gets the settings to copy:** the address as username, the server's name, port 993 for IMAP and 465 for sending, both SSL/TLS, or 587 with STARTTLS. Outlook needs Microsoft's Autodiscover, so it copies them too.

### The Network page

Sending, receiving, fetching pictures, and the lookups Mail needs are each listed ([decision 11](0011-the-network-page.md)). Blocklists aren't asked. If they're added, they get a switch of their own, since each lookup tells the list which server sent mail to this one.

### Build order

Your own domain comes before moving from Gmail, since a domain is what makes Accordion a mail server rather than another app for Gmail. Moving from Gmail needs no open port, so a home behind carrier-grade NAT waits longer for it. The developer chose this order on December 13, 2026.

1. **The store:** contents, mailboxes, labels, threads, the Maildir, and the sandboxed reader.
2. **The web client:** the list, threads, search, writing, attachments, and mail between people on the same server.
3. **Your own domain:** DNS setup and checks, receiving, sending, and spam.
4. **Moving from Gmail:** Takeout's mail, with labels and threads, categories in Mail, and fetching from an existing account. An import keeps many messages in one go: one at a time takes about 41 ms each on the developer's PC, since each is flushed to disk, which is over an hour for 100,000.
5. **The rest of the web client:** rules, snooze, scheduled send, undo send, aliases, and catch-all.
6. **Mail apps:** IMAP and sending, app passwords, and setup files for Apple devices and Thunderbird.

## Open questions

- **Mail apps away from home** (step 6). Until the phone app exists, a phone's own mail app can't reach the server from outside. An admin could turn on ports 993 and 465 under a hidden label of the server's name, with the wildcard certificate link sharing uses, answering only handshakes that name it, with mail app passwords only and limits on failed sign-ins. Or mail apps wait for the phone app's tunnel. Decided after mail apps work at home, by how near the phone app is.
- **How much memory an IMAP connection's sandbox takes** on a Raspberry Pi, which decides whether each connection keeps a process of its own.
- **Can mail come in on port 25** at the developer's home? Not tried yet. The receiving page's test answers it.
- **Deleting an account** deletes its mail. Giving someone's mail to another person, as their files can be, needs a design.
- **Groups' mail,** such as `kids@`, and mail shared between people.
