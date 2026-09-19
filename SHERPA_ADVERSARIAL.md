# Sherpa adversarial file

Audit of [https://pocketfm.com/sherpa](https://pocketfm.com/sherpa) and the seven PDFs linked from “Our in-house research powering Sherpa by Pocket FM.”

- **Product:** Sherpa by Pocket FM, public launch 2026-09-19.
- **This file:** 2026-09-19.
- **Method:** Fetch the live landing page, hosted PDFs, matching arXiv records, venue calendars, and show pages. Check citations by resolving the stated arXiv IDs. Dates below are from those sources, not from Pocket FM press copy.

This is not a claim that Sherpa does not exist, or that Pocket FM has no writers, catalog, or internal tools. It is a claim that the research theater and hit-series credit on the launch page do not survive inspection.

---

## 1. What is actually true

Pocket FM is a real audio-drama company. Sherpa is a real product launched today (studio at [studio.pocketfm.com](https://studio.pocketfm.com/)). Press on 2026-09-19 (CNBC-TV18, Economic Times, Inc42) repeats company talking points: multi-agent writing tool, “Narrative Intelligence,” free for writers, not a near-term revenue line.

Cofounder Prateek Dixit told Inc42 that closed-source frontier models write one or two episodes reasonably well and fail at 100–200 episode planning; Sherpa’s assistant layer can still call GPT and Claude, while planning/prose use Pocket FM data. That is a product claim, not a paper result.

Vasu Sharma is listed as Head of AI. Several intern / early-career coauthors appear on the PDFs (UCSB undergrad, Princeton/Michigan/Maryland/UIUC students, Gmail corresponding addresses).

The papers that exist are a mix of:

- intern workshop / smoke-test writeups,
- an unfinished draft with `[Placeholder]` / `[TBD]` still in the appendix,
- one LLM-generated-looking preprint with hallucinated citations,
- one negative-result audit that the marketing page files as research that “powers” Sherpa.

None of that is the same thing as “in-house research powering Sherpa” at COLM / ICML / EMNLP / ECCV / SLT.

---

## 2. Venue badges vs the documents

Landing-page badges, then what the PDF / arXiv actually say.

| Landing-page card | Badge(s) on sherpa | What the PDF / arXiv say | Status |
|---|---|---|---|
| Narrative World Model | COLM 2026 | Hosted PDF: “Under review as a conference paper at COLM 2026,” anonymous. arXiv [2607.05577](https://arxiv.org/abs/2607.05577) comments: **Preprint**. Submitted 2026-07-06. | **Overclaim.** COLM 2026 decisions: 2026-07-08. Camera-ready: 2026-08-08. Conference: 2026-10-06–09. A paper still anonymous + “under review” + arXiv “Preprint” in mid-September is not a COLM 2026 paper. |
| Personas to Plot | COLM 2026, Princeton, Michigan | PDF header: **“Published a workshop paper at COLM 2026.”** arXiv [2607.00918](https://arxiv.org/abs/2607.00918). Interns + Gmail. Princeton/Michigan/Maryland/UPF are student affiliations. | **Workshop, not main.** Institution badges are intern affiliations, not a Princeton/Michigan paper. |
| Adaptation, Not Translation | ICML 2026 | Hosted PDF: **Anonymous Authors / Anonymous Affiliation.** No venue header. Appendix still contains `[Placeholder]` and `[TBD]`. No arXiv record found under this title. | **Unfinished draft sold as ICML.** ICML 2026 already ran (notifications ~2026-04-30). An anonymous placeholder PDF in September is not an ICML paper. |
| PAUSE | EMNLP 2026 | arXiv [2608.28633](https://arxiv.org/abs/2608.28633): **Accepted at the 1st Workshop on Culture x AI, ICML 2026.** 6 pages. n=9 chapter pairs. | **Wrong conference.** ICML workshop, not EMNLP. |
| Listener Agents | COLM 2026, UIUC | PDF: “Published as a conference paper at COLM 2026.” UIUC intern. Negative result. Not found on the COLM 2026 accepted-papers listing checked at colmweb.org. | **Unverified main-track claim.** Even if accepted, the paper argues the opposite of the marketing use. |
| VividWorld | ECCV 2026 | Hosted PDF: broken font encoding; body text mostly unreadable. No arXiv record found under this title. | **Unverifiable.** Cannot confirm venue, authors, or numbers from the public PDF. |
| SAGA | SLT 2026 | 4-page IEEE-style note. No arXiv record found. No SLT acceptance line on the PDF. Uses ElevenLabs + Stable Audio 3. | **Unverified venue.** Human listeners beat SAGA on every subjective axis. |

COLM 2026 dates (official): abstract 2026-03-26, full paper 2026-03-31, decisions 2026-07-08, camera-ready ~2026-08-08, conference 2026-10-06–09 (San Francisco). COLM this cycle publicly screened for hallucinated references and AI-generated papers ([Greg Durrett, 2026-07-31](https://gregdurrett.github.io/colm2026-blog/ai-papers.html)).

---

## 3. Paper-by-paper

### 3.1 Narrative World Model — [arXiv:2607.05577](https://arxiv.org/abs/2607.05577)

**Title.** Narrative World Model: Narratology-Grounded Writer Memory for Long-Form Fiction.

**Authors on arXiv.** Mohammad Saifullah, Thomas Kornmaier, Taaha Kazi, Vasu Sharma, Aditya Sanjiv Kanade, Aanand Kumar Yadav.

**What it actually measures.** Retrieval / memory QA, not story generation. A held-constant Opus 4.8 reader answers questions from each system’s chapter-safe evidence. Headline: NWM Graph Retrieval 0.898 vs Graphiti 0.574 on a private 176-item multi-hop slice; 0.625 vs 0.516 on a public 576-item set.

**What the paper itself admits.**

- NWM-conditioned **generation is future work** (abstract/conclusion).
- Public multi-hop vs Graphiti is **not significant** (30–16, p=0.054, n=110).
- Private questions were **model-generated and model-adjudicated**.
- Ablations that strip type labels **do not change accuracy**. The authors then say the lever is “narrative decomposition and query-conditioned retrieval, not the type labels.”
- Private corpus and production backend **withheld**.
- Scoring is a token-coverage rule, not human equivalence.

**Landing-page misuse.** The page says they evaluated NWM “using NarrativeWorldBench” and then quotes the Graphiti 89.8% / 57.4% numbers. Those numbers are from this paper, not from NarrativeWorldBench (a different paper, different method, different metric). A footnote on the page admits the research results are memory-QA, not generated-story quality — then the same section leads with quality / canon-violation / preference charts.

**Other defects.**

- Hosted PDF still uses the COLM anonymous “under review” template after decisions.
- HTML author block is garbled: “Affiliation: Vasu Sharma…” and corresponding email `ullahsaif13407@gmail.com`.
- Gutenberg example IDs in the appendix (pg9746, pg2883, pg26514, pg25186, pg1214) are at least real Project Gutenberg numbers. That is the strongest reproducibility claim in the set, and it is still only the public QA protocol, not Sherpa generation.

**Verdict.** Real preprint of a retrieval system. Not a COLM paper. Not a writing-quality result. Not evidence that Sherpa “offers top quality with the fewest canon violations.”

---

### 3.2 NarrativeWorldBench — [arXiv:2606.17391](https://arxiv.org/abs/2606.17391)

**Not a landing-page card**, but the NWM section links it as the evaluation. This is the most damaged paper in the stack.

**Title.** NarrativeWorldBench: A Frontier-Saturated Benchmark and a Latent World Model for Long-Horizon Co-Creative Audio Drama.

**Authors.** Logan Mann (UCSB undergrad, OpenReview: Computer Engineering 2025–2029), Abdur Rahman, Mohammad Saifullah, Taaha Kazi, Vasu Sharma.

**Venue.** arXiv comments: accepted to **ICML 2026 workshops** HiLD and Culture x AI. OpenReview forum [sKJzEGBY5b](https://openreview.net/forum?id=sKJzEGBY5b): workshop poster, 2026-05-29.

**Architecture contradiction (same system, two papers).**

- OpenReview TL;DR / abstract: N-VSSM is an **R²⁵⁶ Neural-ODE** with a **prefix-tuned Llama-3.1-8B** decoder.
- arXiv abstract / body: N-VSSM is a **Mamba-2** backbone, event-conditioned posterior, 8B decoder.

Those are different models. A camera-ready workshop paper should not swap the backbone.

**Hallucinated citations.** Stated arXiv IDs resolve to unrelated papers:

| Cited as | Stated ID | Actual paper at that ID |
|---|---|---|
| Wei Chen, Hannah Liu, Soyeon Park, Ankit Gupta, Mark O. Riedl. “Story generation as search…” EMNLP 2024 | 2406.05132 | [3D-GRAND](https://arxiv.org/abs/2406.05132): 3D-LLM dataset, CVPR 2025 |
| Jianwei Hu, Priya Anand, Lukas Müller, Tian Zhao. “Structured-memory transformers for long-horizon narrative reasoning.” TACL 2025 | 2502.09981 | [Exploring Neural Granger Causality with xLSTMs](https://arxiv.org/abs/2502.09981), NeurIPS 2025 |
| Yufei Tian, Rohan Sharma, Mei Okabe, Nanyun Peng. “Learned latent planners for long-form text generation.” TACL 2024 | 2403.11118 | [Impact of Starlink constellation on Early LSST](https://arxiv.org/abs/2403.11118), astrophysics |
| Ben Hutchinson, Negar Rostamzadeh, Christina Greaves, Katherine Heller. “Underspecification in localization…” EMNLP 2022 | 2210.07313 | [Bootstrapping Multilingual Semantic Parsers](https://arxiv.org/abs/2210.07313), EACL 2023 |

This is the standard LLM-bibliography failure: invent a title, glue on a nearby arXiv number.

**Tables with no row labels.** HTML/PDF tables report F1 numbers with the model-name column empty. Same bug on compute and horizon tables.

**Implausible corpus.** “1,204 serialized audio drama continuation instances from 38 series, all CC-BY / CC-BY-SA, average episode 4,820 words, arcs 80–412 episodes, median 178.” That is novel-chapter length, not typical Pocket FM episode length, and a large CC-licensed audio-drama library of that shape is not in evidence. “Global production exceeds 60,000 active series with an estimated 2 billion monthly listeners” is unsourced.

**Save-the-Cat as a 14-class F1 for 200-episode audio drama.** Feature-film beat sheet applied as the primary metric for serialized audio. Conceptually wrong even if the numbers were real.

**Unreleased “open” artifacts.** Paper promises benchmark, traces, harness, weights, Cultural Transfer Function, and “a runnable reproduction recreates every table in under 6 H100-hours.” No GitHub / Hugging Face release found under this name.

**Compute theater.** Pretrain Mamba-2 8B on 480B tokens, 384 H100s for 9.4 days, 3,600 H100-days pretraining. First author is a first-year undergrad. Possible internship compute; not independently checkable.

**Verdict.** Workshop poster with a swapped architecture, hallucinated bibliography, unlabeled tables, and an unreleased “open” benchmark. Do not treat any number from this paper as a fact about Sherpa.

---

### 3.3 Personas to Plot — [arXiv:2607.00918](https://arxiv.org/abs/2607.00918)

**Title.** From Personas to Plot: Character-Grounded Multi-Agent Story Generation for Long-Form Narratives.

**System names.** MAGNET (generation) and ATLAS (hallucination graph). Neither name appears on the Sherpa product page.

**Authors.** Aayush Aluru*, Chloe Ho* (Princeton), Muhammad Hammouri (Michigan), Kerry Luo (Maryland), Myra Malik, Ryan Lagasse†, Arjun Bahuguna† (UPF), Vasu Sharma†. Emails include `aayush.aluru09@gmail.com`, `kerryluo1@gmail.com`, `arjunbahuguna251@gmail.com`.

**What it actually is.** Intern multi-agent loop: character agents (LoRA-DPO Gemma-4-31B, 1,012 preference pairs), Gemini 2.5 Flash critic, Opus 4.7 narrator/goal generator, GPT-5.4-mini as editor/judge. Cost disclosed: **$299.94 API + ~94 GPU-hours / $212**.

**n=1 at the headline length.** 2-page and 20-page: three stories. **100-page: one story.** The 41 annotation drop and 50% hallucination drop (12 → 6) are that single story. Landing-page prose (“41 and 50%”) treats a count drop and a one-story ratio as a system result.

**Same unlabeled-table bug** as NarrativeWorldBench (method column empty in Tables 1–3, 6).

**Judge is the product.** Primary metrics are LLM-editor annotation counts and LLM pairwise rubrics. Human check: 75 editor annotations on a 20-page story, ~90% agreement; 44 pairwise decisions. Atlas is validated on three LLM-generated screenplays with planted hallucinations.

**Citation slip.** Lu et al. 2026 ([2601.10387](https://arxiv.org/abs/2601.10387), “The assistant axis”) is cited for “character inconsistency and plot discontinuity” in long-form narratives. That paper is about default assistant personas in chat models, not story generation.

**Not Pocket FM proprietary models.** The stack is Anthropic / Google / OpenAI APIs plus a small Gemma adapter. This does not support “powered by our custom proprietary models.”

**Verdict.** Fine as a student workshop report. Not COLM main. Not Sherpa. Not 100-page science.

---

### 3.4 Adaptation, Not Translation — hosted PDF only

**URL.** [https://pocketfm.com/about-us/research/adaptation-not-translation.pdf](https://pocketfm.com/about-us/research/adaptation-not-translation.pdf)

**Landing page.** “ICML 2026,” published June 16, 2026.

**PDF.** Anonymous authors, anonymous affiliation, no conference footer. Claims 65% / 64% / 27% error reductions and a production A/B test with “listener retention comparable to human-adapted content.”

**The appendix is still a draft.**

> “Material is added incrementally; placeholders mark sections to be filled in subsequent revisions.”

Concrete leftovers:

- `[Placeholder: model, sliding-window size and stride, output schema.]`
- `[Placeholder: canonicalization tuple, embedding model, alias-merge cosine threshold…]`
- `[Placeholder: JSON schema with keys for naming conventions…]`
- `[Placeholder: an abridged P for the zh-China en-USA pair.]`
- `[Placeholder: per-relationship-type weights…]`
- Table 3 “Judge calibration”: every cell **`[TBD]`**
- B.5–B.9, B.8: more `[Placeholder]` / `[TBD]` for judge disagreement, native-annotator design, dataset characteristics, Cohen’s κ targets

A paper that has not filled in its evaluation appendix cannot be an ICML 2026 result. It also cannot support the localization globe on the Sherpa page.

**Verdict.** Unfinished internal draft. Do not cite. Do not treat the 65/64/27% figures as measured.

---

### 3.5 PAUSE — [arXiv:2608.28633](https://arxiv.org/abs/2608.28633)

**Title.** PAUSE: Editable Strategy Artifacts for Long-Form Cultural Story Adaptation.

**Authors.** Taaha Kazi, Vasu Sharma, Mohammad Saifullah, Abdur Rahman. Correspondence: `taaha.kazi@pocketfm.com`.

**Actual venue.** ICML 2026 workshop “Culture x AI,” 6 pages.

**Landing-page badge.** EMNLP 2026. Wrong.

**What it measures.** n=**9** edited-vs-control chapter pairs from two Chinese web novels. Judges pick the edited-strategy output 9/9. Marker audit: target markers 8/9 edited, 0/9 control. The paper calls this a “smoke-scale edit-adherence study” and **explicitly not** a claim of cultural adequacy or literary quality.

**Verdict.** Tiny workshop demo that human JSON edits can reach later chapters. Marketed as EMNLP.

---

### 3.6 Listener Agents — hosted PDF

**URL.** [https://pocketfm.com/about-us/research/listener-agents.pdf](https://pocketfm.com/about-us/research/listener-agents.pdf)

**Title.** More Context Is Not Validation: A Baseline-First Audit of Action-Grounded LLM Listener Agents.

**Authors.** Chinmay Rawat† (UIUC intern), Taaha Kazi, Vasu Sharma.

**This paper is a negative result.** The authors say so.

1. Action memory vs summary persona: only Sonnet/Opus get reliable ROC AUC gains. Haiku 0.502, Gemini 0.497 — coin flip. Best Sonnet **0.572**.
2. On a frozen 306-task cohort, a **five-fold listener-grouped calibrated prior (Brier 0.216) beats the grounded LLM hybrid (0.235)**. “Proposition 2 is not satisfied.”
3. Adding historical content **worsens** Brier vs a raw-candidate arm.
4. The label (episode position ≥ 4) mixes autoplay, skipping, and missing playtime. 11.3% of rows have under three seconds of daily playtime; 50.5% of recent action-memory entries have zero minutes. Construct validity fails.

Conclusion: “more context is not validation… calibrated non-LLM prediction remains difficult to beat.”

**Marketing use.** Filed under research “powering Sherpa,” with a UIUC badge, as if it validates listener/feedback agents. The paper says the opposite, and says simulated reactions can stereotype listeners.

**LLM-usage note in the PDF.** “LLMs were used as writing and editing aids and to assist implementation of experiment code from author-specified designs.” Citations in this one look like real papers (Park, Argyle, Santurkar, Reddy et al.). This is the most honest document in the set, and the launch page still misfiles it.

**Verdict.** Intern audit of a failed listener-agent idea. Not a Sherpa capability proof. COLM main-track stamp unverified.

---

### 3.7 VividWorld — hosted PDF

**URL.** [https://pocketfm.com/about-us/research/vividworld.pdf](https://pocketfm.com/about-us/research/vividworld.pdf)

**Landing page.** “Grounding the Visual Axis of a Narrative World Model… ECCV 2026,” published 2026-08-24.

**PDF.** Custom font encoding is broken. Extracted text is garbage. Figures show an NWM-substrate → visual-state → continuity → identity/entity → DAG pipeline, i.e. a character-reference image system for Pocket Saga / visual drama, not for Sherpa prose.

No arXiv record under this title. ECCV 2026 acceptance cannot be checked from the public file.

**Verdict.** Unreadable public artifact. Treat as unverified.

---

### 3.8 SAGA — hosted PDF

**URL.** [https://pocketfm.com/about-us/research/saga.pdf](https://pocketfm.com/about-us/research/saga.pdf)

**Title.** SAGA: Script-to-Audio-Generation-Agent.

**Authors.** Tanish Sahu, Gautham Das, Shubham Sharma, Nishant Singh, Mudit Batra, Shrikant Venkataramani, Vasu Sharma. Email `shubhams@pocketfm.com`.

**Landing-page badge.** SLT 2026. Not on the PDF.

**Stack.** Lane B: **ElevenLabs TTS** + **Stable Audio 3** for SFX/BGM. Not a Pocket FM foundation model. The “custom proprietary models” line in press does not describe this pipeline.

**Abstract vs Table II.** Abstract: “SAGA matches the quality of a human-in-the-loop workflow in objective evaluation scores.” Table II, professional sound engineers, mean ± 95% CI:

| Dimension | Human | SAGA |
|---|---|---|
| Overall audio quality | 7.48 ± 0.21 | **5.56 ± 0.29** |
| Music quality | 6.90 ± 0.27 | 5.38 ± 0.29 |
| Music mood mapping | 6.66 ± 0.36 | 5.22 ± 0.32 |
| SFX quality | 6.86 ± 0.32 | **4.58 ± 0.23** |
| SFX sync / timing | 7.28 ± 0.24 | 5.78 ± 0.36 |
| Mix balance | 6.92 ± 0.25 | 5.40 ± 0.25 |
| Audio levels | 7.24 ± 0.26 | 6.12 ± 0.26 |

Humans win every axis. The authors then say SAGA is still “broadcast-ready.” Meta Audiobox-Aesthetics (an automatic rater) is what “matches.” Production-time 11h vs 18min compares a human pipeline that includes **recording voice talent** to TTS.

**Verdict.** Vendor-API mixer with an automatic score that disagrees with the human table. Not SLT-verified from the file. Does not support “studio-grade audio drama” as equal to human mastering.

---

## 4. Landing-page evaluations that are not in the papers

The NWM paper says generation eval is future work. The page still ships three unpublished charts:

1. **“Sherpa offers top quality with the fewest canon violations.”** Continuation-of-book, judges score quality and count contradictions. No paper, no n, no judge protocol in the research PDFs.
2. **“Sherpa is preferred over other harnesses in all comparisons.”** Blank-page assignment through “seven Claude Code and Codex configurations,” blinded pairwise judges, four craft axes. Extracted table is garbled (missing comparison names, doubled percentages, empty Longform cells). No paper.
3. **“92% or higher preference share against Sudowrite and Fabula.”** Fifteen episodes from a blank page. Same garbled-table problem. No paper.

Footnote on the page: “Research results measure story-memory question answering with automatic scoring, not generated-story quality. The private questions were model-generated and model-adjudicated.”

That footnote is correct and is ignored by the headlines around it.

Press (Inc42, 2026-09-18) is more careful than the site: Dixit says the assistant layer can use GPT and Claude. The site’s harness chart is then a comparison of Sherpa-the-product against coding agents, which may themselves be calling the same frontier models. Without a methods doc, the 89–100% bars are advertisements.

---

## 5. “Hit series. Created with Sherpa.”

Sherpa public launch: **2026-09-19**. The grid is existing Pocket FM catalog, relabeled.

| Show | Author | Plays on page | Independent date | Sherpa-created? |
|---|---|---|---|---|
| Brahmyodha: The Destroyer | Ajit Kumar | 214.2M (page) / 283.2M (show page) / 275.2M (CNBC, Aug 2026) | Show page dated **2025-07-11**. JioSaavn episodes **2025-10-08**. Facebook promo **2025-10-17**. **1,363 episodes**, “Ajit Kumar and 4 more,” Virtual Voice. | **No.** Year-plus of catalog before launch. CNBC quote does not say he wrote the hit with Sherpa: “It does not take the place of the writer; it helps the writer keep going.” |
| Twists of Love & Revenge | Venu Reddy | 87.8M (page) / 95M (DE show page) | DE show page **2024-11-26**. **1,079 episodes.** YouTube shorts **2025-06-02**. | **No.** |
| The System Creation: Intergalactic Entry | Steven Ade | 7.5M (page) / 7.7M (show) | Show page **2024-03-18**. LA Tribune profile **2025-04-29** (already a hit, ~700K then). YouTube **2024-12-17**. **1,127 episodes.** Writer talk 2025-09-09 describes joining via an in-app writer link, not Sherpa. | **No.** |
| Her Secret Twins | Oyindamola Aduke | 60.5M | Not fully dated in this pass. Same grid pattern. | Unverified; do not take the Sherpa label as evidence. |
| Owen & Liam | Desiree Nephus | 23.8M | Not fully dated in this pass. | Unverified. |
| Princess Ebony & the Silver Dragon | E Joy Walker | 9.7M | Not fully dated in this pass. | Unverified. |

A 1,000+ episode show with hundreds of millions of plays cannot have been “created with” a tool that launched today. Early-beta use of later episodes is possible; the heading is still false for the body of the work.

Related company fact, not a Sherpa writing result: Pocket FM has said AI already powers ~90–93% of production (Inc42 2026-09-18, Superpower Daily 2026-09-10). That is TTS / post / factory output on the listening app, which is consistent with “Virtual Voice” on these show pages. It is not evidence that Sherpa wrote Brahmyodha.

---

## 6. Product copy vs the papers

| Site / press claim | What the files support |
|---|---|
| “World’s most powerful AI story writing partner” | Unfalsifiable marketing. |
| “Powered by our custom proprietary models” (Vasu Sharma, CNBC) | Personas/SAGA/Listener Agents call Opus, Sonnet, Gemini, GPT-5.4, Gemma, ElevenLabs, Stable Audio. Dixit to Inc42: assistant layer can use GPT and Claude. |
| Narrative World Model keeps chapter 50 consistent with chapter 1 | NWM paper is QA over already-written books, not generation. Generation = future work. |
| Preference vs Claude Code, Codex, Sudowrite, Fabula | Unpublished. Tables broken. |
| COLM / ICML / EMNLP / ECCV / SLT research grid | See §2. At best: ICML/COLM **workshops**, one unfinished anonymous PDF, one unreadable PDF, one SLT-unverified note. |
| Princeton, Michigan, UIUC as research partners | Student intern affiliations. |
| Studio-grade audio from Sherpa | SAGA: humans beat the system on every engineer rating; TTS is ElevenLabs. |
| Localization “adapts culture, not just words” | Backed by an ICML-workshop smoke test (n=9) and a draft whose appendix is still placeholders. |
| Feedback agent / listener enjoyment | Listener-agent paper: calibrated prior wins, labels don’t measure listening, more context can hurt. |

---

## 7. Recurring production tells

These show up across multiple PDFs, not just one intern writeup.

1. **COLM/ICML style files left on** after the relevant decision date (“under review,” “anonymous,” or “published as a conference paper” without a proceedings ID).
2. **Unlabeled result tables** (NarrativeWorldBench, Personas to Plot). LaTeX row names dropped.
3. **Hallucinated or mis-keyed citations** (NarrativeWorldBench for sure; Personas cites the Assistant Axis paper as a story-coherence paper).
4. **LLM-as-judge as the only scale metric**, with tiny human audits.
5. **n=1 or n=9 sold as system results.**
6. **Gmail corresponding authors** on work presented as Pocket FM / Princeton / Michigan science.
7. **Architecture or venue changing between OpenReview, arXiv, hosted PDF, and the marketing card.**
8. **Placeholders shipped** (Adaptation appendix).
9. **Broken PDF encoding** (VividWorld).
10. **Negative or human-losing tables** filed under “powers Sherpa.”

---

## 8. Press that just reprinted the deck

Same-day pickup (2026-09-19): CNBC-TV18, Economic Times, Indian Television, Storyboard18, NewsBytes, Tribune. Copy is the company release (agents, NWM, 770k titles, 550k creators, 5.5B play hours, 75× production, Ajit Kumar quote). None of them appear to have opened the PDFs.

Inc42 (2026-09-18) is slightly better: margin target, GPT/Claude in the assistant layer, Sherpa not a revenue product.

---

## 9. Open items (not blocking the conclusions above)

- Full COLM 2026 OpenReview dump for Listener Agents / NWM (site moved toward colm.cc; accepted-papers HTML was a 404 on one fetch). Would only change the Listener Agents row from “unverified” to accepted-or-not; it would not change the negative result.
- Remaining three hit-series first-publish dates (Her Secret Twins, Owen & Liam, Princess Ebony).
- Whether any GitHub exists for NarrativeWorldBench / N-VSSM weights.
- ECCV 2026 and SLT 2026 program search once those programs are fully public.
- Live Sherpa product behavior vs the agent diagram (not tested in this pass).

---

## 10. Bottom line

Sherpa is a launched writing UI on top of Pocket FM’s catalog and, by the company’s own interviews, a mix of proprietary pieces and frontier APIs.

The launch page’s research section is not a record of that system. It is:

- a retrieval preprint still wearing a COLM submission template,
- a workshop paper with a fake bibliography and two architectures,
- intern MAGNET/ATLAS work on API models, n=1 at 100 pages,
- an **unfinished** localization draft with `[TBD]` in the results appendix,
- a 9-pair ICML-workshop demo badged as EMNLP,
- a **negative** listener-agent audit badged as COLM + UIUC,
- an unreadable “ECCV” PDF,
- a four-page mixer note that **loses to humans** on every engineer score, badged as SLT,

plus unpublished 90%+ preference bars and a “created with Sherpa” shelf of shows that were already on the app in 2024–2025.

Treat every number on https://pocketfm.com/sherpa as marketing until the matching paper (a) exists, (b) matches the badge, and (c) actually measures generation, not a quiz, a smoke test, or an automatic rater.

---

## Sources (primary)

- Landing page: https://pocketfm.com/sherpa
- Hosted PDFs: `/about-us/research/{narrative-world-model,personas-to-plot,adaptation-not-translation,pause,listener-agents,vividworld,saga}.pdf`
- arXiv: [2607.05577](https://arxiv.org/abs/2607.05577), [2606.17391](https://arxiv.org/abs/2606.17391), [2607.00918](https://arxiv.org/abs/2607.00918), [2608.28633](https://arxiv.org/abs/2608.28633)
- Citation checks: [2406.05132](https://arxiv.org/abs/2406.05132), [2502.09981](https://arxiv.org/abs/2502.09981), [2403.11118](https://arxiv.org/abs/2403.11118), [2210.07313](https://arxiv.org/abs/2210.07313)
- COLM 2026 dates: https://colmweb.org/dates.html
- Shows: Brahmyodha `…/show/f43f4253…`, Twists `…/show/234ed471…`, System Creation `…/show/a6268ee1…`
- Press: CNBC-TV18 2026-09-19; Inc42 2026-09-18; LA Tribune 2025-04-29 (Steven Ade)
