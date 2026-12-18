# ผลการทดสอบ codemap กับโปรเจกต์ใน ~/Projects

วันที่สแกน: 2026-12-18

เครื่องมือคือ [codemap-lint](https://github.com/wongsakornku/codemap-lint) รุ่น `0.1.0` จากซอร์สในเครื่อง `Projects/codemap-lint` (คำสั่ง `codemap --check` และ `codemap --check-docs`). ตัวตรวจใช้ไลบรารีมาตรฐานของ Python เท่านั้น อ่านไฟล์ตาม `.gitignore` แล้วหาสัญญาที่เชื่อมด้วยสตริง เช่น route กับ `fetch`/Axios, id ใน DOM, คีย์ env และชื่อที่ backtick ไว้ในเอกสาร

ขอบเขตคือ git repository 195 แห่งที่อยู่ใน `/Users/wonsakorn.kon/Projects` ความลึกไม่เกิน 3 ชั้น รวมโฟลเดอร์ที่ไม่มี git แต่มีซอร์ส (`MiniDeck`, `AppleApp/TabTab`, `Games/MyGames` ถ้ามี). ไม่สแกน `PYENV/` และ `Backups/`. เวลารวมของการสแกนประมาณ 54 วินาที-ซีพียู

แต่ละโปรเจกต์มี 10 ข้อ เรียงจากยากไปง่าย. ข้อที่ขึ้นต้นว่ายืนยันคือผลจากเครื่องมือในรอบนี้. ข้อที่ขึ้นต้นว่าแนะนำหรือช่องว่างของเครื่องมือคือสิ่งที่ควรปรับจากรูปของ repo และจากภาษาที่ codemap รองรับ. รายการ `unmapped_fetches` ของแอปหน้าบ้านหรือชุดทดสอบมักหมายถึง API อยู่คนละ repo ไม่ได้แปลว่าเส้นนั้นพังในต้นไม้เดียว

## ภาพรวม

- โปรเจกต์ที่สแกนสำเร็จ: 195
- มีอย่างน้อย 1 error ของตัวตรวจ (fetch ไม่มี route, คีย์ config ที่อ่านไม่เจอ, DOM id หาย, method ไม่ตรง): 27 หลังสามเฟสด้านล่าง (รอบแรกคือ 32)
- มีอย่างน้อย 1 info: 91
- เอกสารมี token ที่หาในโค้ดไม่เจอ: 16
- รอบแรกไม่พบ `method_mismatches` และ `missing_onclick_handlers`

| ภาษาหลัก | โปรเจกต์ | มี error | มี info | เอกสารหลุด |
| --- | ---: | ---: | ---: | ---: |
| Java | 28 | 1 | 26 | 2 |
| Kotlin | 29 | 2 | 27 | 1 |
| TypeScript | 35 | 11 | 16 | 3 |
| JavaScript | 28 | 7 | 13 | 1 |
| Python | 18 | 3 | 4 | 6 |
| Swift | 2 | 0 | 0 | 1 |
| Groovy | 4 | 0 | 1 | 0 |
| Robot Framework | 31 | 2 | 1 | 2 |
| Gherkin | 7 | 0 | 0 | 0 |
| Shell | 3 | 0 | 0 | 0 |
| Config | 3 | 1 | 3 | 0 |
| Unknown | 7 | 0 | 0 | 0 |

## สิ่งที่ควรปรับตามภาษา

### Java และ Kotlin

ตัวตรวจ flatten คีย์ YAML ซ้อนเป็นชื่อแบบจุด รวมค่าที่เหลือแต่คอมเมนต์ในบรรทัดเดียวกัน (`aig: #placeholder#`) และยังอ่าน `application*.yml` ที่ `.gitignore` ตัดไว้. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่านทั้งชื่อในโค้ด ชื่อ kebab และชื่อ snake. ตรวจซ้ำแล้ว `MYPOLICY/insurance-auth-server` ไม่เหลือ `unknown_setting_reads` (รอบแรก 34 คีย์ รวม `encryptPassword.aig`). ที่ยังเหลือเป็นคนละชื่อกับ YAML: `Saving/acm-saving-service-api` อ่าน `request-timeout-in-ms` แต่ไฟล์คือ `request-time-out-in-ms`, `QR/acm-merchant-qr-service` อ่าน `kafka.topics.merchant-update` แต่ไฟล์คือ `app.kafka.topics.merchant-update`, และ `AVB/acm-wallet-payment-service-openshift` อ่าน `info.build.version` ซึ่งไม่อยู่ใน YAML. บริการเหล่านี้ส่วนใหญ่ไม่มี UI ใน repo เดียวกัน ดังนั้น `--check` คนเดียวไม่คร่อมสัญญาที่หน้าเว็บเรียก

### TypeScript และ JavaScript

แอป Next และ SPA เรียก `/api/...` ผ่าน Axios ด้วยสตริงลิเทอรัลได้ชัด เช่น `acm-saving-ui` เรียก `` `/api/open/accounts` `` ใน `src/api/NDIDAccountAPI.js`. ใน repo หน้าบ้านไม่มี route ให้จับคู่ จึงขึ้น `unmapped_fetches` ทั้งก้อน. ชุด Cypress ก็โดนนับแบบเดียวกัน. `createFileRoute` ของ TanStack Start ถูกอ่านเป็น route แล้ว: ตรวจซ้ำ `TEST/crypto` แล้ว `unmapped_fetches` ของ `/api/resume-chat` เป็น 0. URL เต็มรวม `localhost` คง origin ไว้. `AI/FineTune` ยังขึ้น 1 จุด เป็น `POST http://localhost:11434/api/generate` เพราะ Ollama ไม่มี route ใน repo. base URL ที่ประกอบจาก env ยังต้องเป็นลิเทอรัลหรือ proxy prefix ถ้าอยากให้ตัวตรวจตาม path ได้. path ข้ามบริการควรแยก baseline ออกจากบั๊กใน repo ที่มีทั้งสองชั้น

## ผลหลังแก้สามเฟส

รอบแรกของตารางด้านบนมาจาก codemap 0.1.0. สามเฟสถูกใส่ในซอร์สของ repo นี้แล้วยิง `--check` ซ้ำกับโปรเจกต์ที่เฟสนั้นแตะ

1. Flatten คีย์ YAML, นับสเกลาร์ที่เป็นคอมเมนต์, อ่าน `application*.yml` ที่ถูก gitignore, และเดิน `@ConfigurationProperties`
2. อ่าน `createFileRoute` พร้อม `server.handlers` เป็น route ของ TanStack Start
3. คง origin ของ URL เต็มไว้ใน `unmapped_fetches` และไม่สมมติว่าทุกการเรียกอาร์กิวเมนต์เดียวคือ GET

ห้าโปรเจกต์หลุดจากกลุ่ม error: `MYPOLICY/insurance-auth-server`, `ACCOUNT/acm-linked-account-service`, `MYPOLICY/acm-insure-miniapp-gateway`, `MERCHANT/acm-merchant-noti-creator`, `TEST/crypto`. ช่อง error ในตารางภาษาหักเฉพาะห้าโปรเจกต์นี้จากรอบแรก จึงเป็น Java 1, Kotlin 2, TypeScript 11. การยิง `--check` ครบ 195 repo ด้วยซอร์สปัจจุบันเจอโปรเจกต์ที่มี error 26 แห่ง เพราะตัวจับ route ที่อยู่ใน working tree อยู่แล้วทำให้บางแอปหน้าบ้านจับคู่ได้เพิ่ม และ `BIZ/acm-merchant-portal-ui` ขึ้น `method_mismatches` 2 จุดจาก `axios.post` ไปเส้นที่ประกาศแค่ GET. หัวข้อรายโปรเจกต์ที่ไม่ได้เขียนใหม่ยังเป็นตัวเลขรอบแรก

### Python

รองรับ FastAPI และ Flask. สคริปต์, จ๊อบ, และไลบรารีที่ไม่มี route จะได้ผล `--check` เงียบแม้สัญญายังอยู่ในการเรียก HTTP แบบประกอบสตริง. โปรเจกต์ Python ในชุดนี้ควรมี `--outline` ก่อนอ่านไฟล์ยาว และมี `.env.example` ให้ครบชื่อที่อ่าน

### Robot Framework, Gherkin, Groovy, Swift, PHP

ไม่มี parser. โฟลเดอร์ทดสอบและแอป Swift/PHP ที่ `--check` ผ่าน แปลว่าเครื่องมือไม่ได้มองภาษาหลัก. ใช้ `--find` ค้น path เป็นข้อความได้ แต่ห้ามใช้ exit code นี้แทนการรันเทสต์ของภาษานั้น

### คลังคอนฟิก

`CONFIG/acm-tmn-eks-app-configs` ทำให้ `unused_settings` พุ่งหลักหมื่นเพราะ YAML ของทุกบริการถูกมองเป็นสัญญาชุดเดียว. รันทีละ `--root`

### ภาษาที่ไม่พบในชุดนี้

ไม่มี repo ที่ภาษาหลักเป็น Go หรือ Vue ทั้งที่เครื่องมือรองรับสองภาษานี้แล้ว. ยังไม่มี C# และ Rust เป็นภาษาหลัก

## โปรเจกต์ที่ตัวตรวจส่งเสียงดังสุด

| โปรเจกต์ | ภาษาหลัก | unmapped | unknown settings | DOM | docs |
| --- | --- | ---: | ---: | ---: | ---: |
| `BIZ/acm-biz-connect-staff-management-cypress` | TypeScript | 46 | 0 | 0 | 0 |
| `Saving/acm-saving-ui` | JavaScript | 32 | 0 | 1 | 0 |
| `BIZ/acm-biz-connect-report-web` | JavaScript | 23 | 0 | 0 | 0 |
| `OAG/acm-oag-mini-app` | TypeScript | 22 | 0 | 0 | 0 |
| `TEST/acm-irs-wallet-mini-app` | TypeScript | 15 | 0 | 0 | 0 |
| `BIZ/biz-connect-admin-web` | JavaScript | 13 | 0 | 0 | 0 |
| `CONFIG/acm-tmn-eks-app-configs` | Config | 13 | 0 | 0 | 0 |
| `Meta/MetaTrader` | Python | 1 | 0 | 7 | 20 |
| `TEST/acm-financial-backoffice-ui-eks` | JavaScript | 0 | 0 | 6 | 0 |
| `PERF/acm-performance-scripts` | JavaScript | 0 | 0 | 6 | 0 |
| `AI/DevTool` | TypeScript | 5 | 0 | 0 | 0 |

## Java

28 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `MYPOLICY/insurance-auth-server`

ภาษา: Java 69, YAML 2, XML 1. เวลาสแกน 174 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 9, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap หลังเฟส YAML.** รอบแรก `unknown_setting_reads` 34 คีย์ รวม `encryptPassword.aig`. ตรวจซ้ำแล้วเป็น 0. `application.yml` ถูก `.gitignore` ด้วย `*application.yml` และค่าลูกเป็นคอมเมนต์ในบรรทัดเดียวกัน (`aig: #aig_encrypt_password#`). ตัวตรวจอ่านไฟล์นี้แล้ว flatten เป็นชื่อแบบจุด
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 69, YAML 2, XML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 9 คีย์ เช่น `acm-logger.masking.enable`, `artifact`, `description`, `name`, `version`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 174 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `ACCOUNT/acm-linked-account-service`

ภาษา: Java 94, XML 2, YAML 1. เวลาสแกน 118 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 4, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap หลังเฟส YAML.** รอบแรก `unknown_setting_reads` คือ `spring.rabbitmq.password` และ `spring.rabbitmq.username`. ตรวจซ้ำแล้วเป็น 0 เพราะคีย์ซ้อนถูก flatten. `unused_settings` เหลือ 4 คีย์ เช่น `core-service.endpoint.enable_dynamic_modification`, `linked-account-api.key.jenkins`, `logbook.exclude`, `logbook.write.level`
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 94, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` เหลือ 4 คีย์ตามข้อ 1. คีย์ที่ตรงฟิลด์ `@ConfigurationProperties` ถูกหักออกแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 118 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MYPOLICY/acm-insure-miniapp-gateway`

ภาษา: Java 33, YAML 2, XML 1. เวลาสแกน 71 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 23, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap หลังเฟส YAML.** รอบแรก `unknown_setting_reads` คือ `spring.data.redis.password`. ตรวจซ้ำแล้วเป็น 0. `unused_settings` เป็น 23 หลังเห็นคีย์ซ้อนใน YAML
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 33, YAML 2, XML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 23 คีย์ เช่น `acm-logger.interceptor.request.enable`, `acm-logger.interceptor.response.enable`, `acm-logger.masking.custom.enable`, `acm-logger.masking.custom.pattern`, `acm-logger.masking.custom.replacePattern`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 71 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `AVB/acm-wallet-payment-service-openshift`

ภาษา: Java 270, YAML 82, Shell 16, XML 2, Groovy 2. เวลาสแกน 284 ms. error หลัก: unmapped 0, unknown settings 1, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 15, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap หลังเฟส YAML.** `unknown_setting_reads` ยังเหลือ 1 คีย์ คือ `info.build.version`. คีย์นี้ไม่อยู่ใน YAML ที่ตัวตรวจอ่าน และมักถูกเขียนตอน build โดย spring-boot plugin. เปิด `pom.xml` ก่อนสรุปว่าคีย์หาย
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 270, YAML 82, Shell 16, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 15 คีย์ เช่น `endpoints.metrics.enabled`, `endpoints.prometheus.id`, `endpoints.prometheus.sensitive`, `hikari.main.datasource.configuration.connection-init-sql`, `hikari.main.datasource.driver-class-name`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 284 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MERCHANT/acm-merchant-daemon-eks`

ภาษา: Java 412, YAML 3, XML 2. เวลาสแกน 289 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 65, เอกสารหลุด 10.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 10 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `DataMaskingUtil` (name) ใน `docs/LOGGING_QUALITY_CONTROL.md:38`; `traceId` (name) ใน `docs/LOGGING_QUALITY_CONTROL.md:585`. ตรวจไฟล์ที่ถูกสแกน 6 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 65 คีย์ เช่น `application.aws.region`, `application.aws.s3.local-temp-dir-path`, `application.aws.s3.merchantResource.bucketName`, `application.aws.sqs.maxConCurrent`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
3. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 412, YAML 3, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
4. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
5. **ปานกลาง · แนะนำ.** ชื่อลงท้าย `-eks` มักเป็นคู่ของ repo เดิม. เทียบสัญญา route/env กับตัวที่ไม่ติด `-eks` หลังย้ายคลัสเตอร์
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 289 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `AI/AIComanay`

ภาษา: Java 1863, JavaScript 218, Robot Framework 162, YAML 84, TypeScript 57, HTML 54. เวลาสแกน 288 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 7.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 7 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `tasks/TER-001.md` (path) ใน `AGENTS.md:217`; `output/TER-001/` (path) ใน `AGENTS.md:218`. ตรวจไฟล์ที่ถูกสแกน 1 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 1863, JavaScript 218, Robot Framework 162, YAML 84). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** มีทั้ง JVM และไฟล์ JS/TS ในต้นเดียวกัน. รัน `--find` ด้วย path จริงของ UI หลังแก้ controller ทุกครั้ง
4. **ปานกลาง · ยืนยันจาก codemap.** fetch ที่ตรง proxy ของ Vite/dev server 16 จุด จึงถูกย่อเป็น info เช่น `GET /api/tasks` ที่ `output/AGENT-WEB/agent-web/src/main.jsx:269`; `GET /api/outputs` ที่ `output/AGENT-WEB/agent-web/src/main.jsx:270`. ตรวจว่าปลายทาง proxy ยังชี้ถูกเซิร์ฟเวอร์
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 288 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MERCHANT/acm-merchant-api-eks`

ภาษา: Java 1917, Kotlin 44, Shell 5, YAML 5, XML 4, Python 2. เวลาสแกน 1230 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 409, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 409 คีย์ เช่น `app.aes.iv`, `app.aes.key`, `app.agent_admin_base_path`, `app.agent_admin_base_path.https`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 1917, Kotlin 44, Shell 5, YAML 5). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · แนะนำ.** ชื่อลงท้าย `-eks` มักเป็นคู่ของ repo เดิม. เทียบสัญญา route/env กับตัวที่ไม่ติด `-eks` หลังย้ายคลัสเตอร์
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 1230 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MERCHANT/acm-merchant-api`

ภาษา: Java 1922, Kotlin 44, YAML 5, XML 4, Shell 3, Python 1. เวลาสแกน 1293 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 281, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 281 คีย์ เช่น `app.aes.iv`, `app.aes.key`, `app.agent_admin_base_path`, `app.agent_admin_base_path.https`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 1922, Kotlin 44, YAML 5, XML 4). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 1 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 1293 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/acm-merchant-api`

ภาษา: Java 1881, Kotlin 44, YAML 6, XML 4, Python 3, Shell 1. เวลาสแกน 1060 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 280, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 280 คีย์ เช่น `app.aes.iv`, `app.aes.key`, `app.agent_admin_base_path`, `app.agent_admin_base_path.https`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 1881, Kotlin 44, YAML 6, XML 4). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 1060 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-backoffice-in-gateway-eks`

ภาษา: Java 40, Shell 3, YAML 3, XML 2. เวลาสแกน 98 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 191, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 191 คีย์ เช่น `application.acquiring.ACQUIRING_ISV`, `application.acquiring.ACQUIRING_X_API_VERSION`, `application.payment.PAYMENT_PLATFORM_ISV`, `application.payment.PAYMENT_PLATFORM_X_API_VERSION`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 40, Shell 3, YAML 3, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · แนะนำ.** ชื่อลงท้าย `-eks` มักเป็นคู่ของ repo เดิม. เทียบสัญญา route/env กับตัวที่ไม่ติด `-eks` หลังย้ายคลัสเตอร์
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 98 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MERCHANT/acm-backoffice-in-gateway`

ภาษา: Java 40, YAML 20, Shell 4, XML 2, HTML 1. เวลาสแกน 109 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 187, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 187 คีย์ เช่น `application.acquiring.ACQUIRING_ISV`, `application.acquiring.ACQUIRING_X_API_VERSION`, `application.payment.PAYMENT_PLATFORM_ISV`, `application.payment.PAYMENT_PLATFORM_X_API_VERSION`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 40, YAML 20, Shell 4, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 109 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/acm-financial-data-service`

ภาษา: Java 332, XML 2. เวลาสแกน 236 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 3, undeclared env 0, unused settings 153, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** route ที่ mount ยังไม่คลี่ได้ 3 จุด เช่น `MerchantController.getWalletMerchantId` ที่ `src/main/java/com/ascendcorp/financial/dataservice/controller/MerchantController.java:30`; `MerchantController.countWalletMerchantId` ที่ `src/main/java/com/ascendcorp/financial/dataservice/controller/MerchantController.java:47`. prefix มาจากตัวแปรหรือการ register แบบ dynamic
2. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 153 คีย์ เช่น `acm-logger.interceptor.exclude-url`, `acm-logger.interceptor.level`, `acm-logger.interceptor.request.enable`, `acm-logger.interceptor.request.enable-body`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
3. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 332, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
4. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 236 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `TEST/acm-cfr-service-api`

ภาษา: Java 398, XML 2, YAML 1. เวลาสแกน 345 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 91, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 91 คีย์ เช่น `ascb.customer-data-service.base-url`, `ascb.customer-data-service.client-name`, `ascb.customer-data-service.path.get-customer-by-document-id`, `ascb.customer-data-service.path.get-customer-by-mobile-number`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 398, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 345 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `ADMIN/acm-admin-portal-in-gw`

ภาษา: Java 44, XML 2, YAML 2, Shell 1. เวลาสแกน 73 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 63, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 63 คีย์ เช่น `acm-logger.masking.custom.enable`, `acm-logger.masking.custom.pattern`, `acm-logger.masking.custom.replacePattern`, `acm-logger.masking.enable`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 44, XML 2, YAML 2, Shell 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 73 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-merchant-daemon`

ภาษา: Java 342, XML 2, YAML 2. เวลาสแกน 200 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 61, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 61 คีย์ เช่น `application.aes.iv`, `application.aes.key`, `application.aws.region`, `application.aws.sqs.maxConCurrent`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 342, XML 2, YAML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 200 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/acm-merchant-daemon`

ภาษา: Java 342, XML 2, YAML 2. เวลาสแกน 191 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 59, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 59 คีย์ เช่น `application.aws.region`, `application.aws.sqs.maxConCurrent`, `application.aws.sqs.maxRetryTime`, `application.aws.sqs.name`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 342, XML 2, YAML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 191 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-admin-portal-in-gw`

ภาษา: Java 36, XML 2, YAML 2, Shell 1. เวลาสแกน 76 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 56, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 56 คีย์ เช่น `acm-logger.masking.custom.enable`, `acm-logger.masking.enable`, `application.authServer.host`, `application.authServer.timeout`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 36, XML 2, YAML 2, Shell 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 76 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `ADMIN/acm-admin-portal-auth-serv`

ภาษา: Java 14, XML 2, YAML 1. เวลาสแกน 79 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 32, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 32 คีย์ เช่น `application.routes.acm-biz-connect-profile.client-id`, `application.routes.acm-insurance-api.client-id`, `application.routes.acm-merchant-api.client-id`, `application.routes.acm-merchant-daemon.client-id`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 14, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 79 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-admin-portal-auth-serv`

ภาษา: Java 14, XML 2, YAML 1. เวลาสแกน 62 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 30, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 30 คีย์ เช่น `application.routes.acm-biz-connect-profile.client-id`, `application.routes.acm-merchant-api.client-id`, `application.routes.acm-merchant-daemon.client-id`, `application.routes.acm-merchant-operator.client-id`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 14, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 62 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-merchant-operator`

ภาษา: Java 125, HTML 4, YAML 3, XML 2. เวลาสแกน 112 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 30, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 30 คีย์ เช่น `app.metrics.statusCodes.200`, `app.metrics.statusCodes.201`, `app.metrics.statusCodes.202`, `app.metrics.statusCodes.400`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 125, HTML 4, YAML 3, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 112 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/acm-kk-gateway`

ภาษา: Java 148, YAML 82, Shell 16, Groovy 2, XML 1. เวลาสแกน 182 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 24, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 148, YAML 82, Shell 16, Groovy 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 24 คีย์ เช่น `resilience4j.circuitbreaker.backends.KKAccountService.failureRateThreshold`, `resilience4j.circuitbreaker.backends.KKAccountService.recordFailurePredicate`, `resilience4j.circuitbreaker.backends.KKAccountService.registerHealthIndicator`, `resilience4j.circuitbreaker.backends.KKAccountService.ringBufferSizeInClosedState`, `resilience4j.circuitbreaker.backends.KKAccountService.ringBufferSizeInHalfOpenState`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 182 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-p2p-noti-creator-service`

ภาษา: Java 42, XML 2, YAML 2. เวลาสแกน 69 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 18, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 42, XML 2, YAML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 18 คีย์ เช่น `acm-logger.masking.custom.enable`, `acm-logger.masking.enable`, `application.meta-webhook-service.access-token`, `application.meta-webhook-service.app-id`, `application.meta-webhook-service.url`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 69 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/acm-tmx-data-consumer`

ภาษา: Java 31, XML 2, Shell 2, Python 1, YAML 1. เวลาสแกน 59 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 15, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 31, XML 2, Shell 2, Python 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 15 คีย์ เช่น `endpoints.autoconfig.enabled`, `endpoints.beans.enabled`, `endpoints.configprops.enabled`, `endpoints.dump.enabled`, `endpoints.env.enabled`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 59 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MYPOLICY/resource-server-private`

ภาษา: Java 478, XML 2, Shell 1, YAML 1. เวลาสแกน 373 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 14, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 478, XML 2, Shell 1, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 14 คีย์ เช่น `ascend.api-wrapper.b2b-users-composite.host`, `ascend.api-wrapper.unorganized-merchant-api.host`, `ascend.api-wrapper.unorganized-merchant-api.path.create-unorganized-merchant`, `barcode-web.campaign-banner-configs.content_type`, `barcode-web.campaign-banner-configs.method`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 373 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `BIZ/acm-merchant-pt-composite`

ภาษา: Java 149, XML 2, YAML 1. เวลาสแกน 153 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 4, undeclared env 0, unused settings 1, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** route ที่ mount ยังไม่คลี่ได้ 4 จุด เช่น `DownloadSubsidySettlementController.handle` ที่ `src/main/java/com/ascendcorp/aplus/controller/DownloadSubsidySettlementController.java:31`; `DownloadV2Controller.getDownload` ที่ `src/main/java/com/ascendcorp/aplus/controller/DownloadV2Controller.java:35`. prefix มาจากตัวแปรหรือการ register แบบ dynamic
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 149, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 1 คีย์ เช่น `default-request-timeout-in-ms`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 153 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `TEST/acm-sns-processor`

ภาษา: Java 23, XML 1. เวลาสแกน 60 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 1, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 23, XML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 1 คีย์ เช่น `message.validation.ttl`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 60 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `ACCOUNT/linked-account`

ภาษา: Java 94, XML 2. เวลาสแกน 116 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 94, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 116 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MERCHANT/kym-file-operator-service`

ภาษา: Java 65, XML 1, YAML 1. เวลาสแกน 74 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Java (Java 65, XML 1, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 74 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

## Kotlin

29 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `Saving/acm-saving-service-api`

ภาษา: Kotlin 607, XML 2, YAML 2, CSS 1. เวลาสแกน 335 ms. error หลัก: unmapped 0, unknown settings 1, missing DOM 0. info: unresolved routes 19, undeclared env 0, unused settings 46, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap หลังเฟส YAML.** `unknown_setting_reads` เหลือ 1 คีย์ คือ `application.account-balance.request-timeout-in-ms`. YAML มี `request-time-out-in-ms` และฟิลด์ `requestTimeOutInMs` ถูกนับว่าอ่านชื่อนั้นแล้ว. `sftp.kkb.password` กับ `sftp.kkb.username` ไม่อยู่ในรายการนี้แล้ว. `unused_settings` ลดจาก 82 เหลือ 46
2. **ปานกลาง · ยืนยันจาก codemap.** route ที่ mount ยังไม่คลี่ได้ 19 จุด เช่น `RebindController.confirmRebind` ที่ `src/main/kotlin/com/ascendcorp/controller/RebindController.kt:63`; `CltGetListTicketByTmnIdController.getListTicket` ที่ `src/main/kotlin/com/ascendcorp/controller/clt/CltGetListTicketByTmnIdController.kt:31`. prefix มาจากตัวแปรหรือการ register แบบ dynamic
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 46 คีย์ เช่น `application.b2b.pem.public-key`, `application.core-service.tmn_x_access_key`, `application.mapi.endpoints.get-party-api`. ปริมาณนี้ยังสูง. คีย์ที่ตรงฟิลด์ `@ConfigurationProperties` ถูกหักออกแล้ว ส่วนที่เหลือไม่มีฟิลด์ให้จับหรือไม่มีผู้อ่าน
4. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 607, XML 2, YAML 2, CSS 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
5. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 335 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `QR/acm-merchant-qr-service`

ภาษา: Kotlin 134, YAML 7, XML 2. เวลาสแกน 154 ms. error หลัก: unmapped 0, unknown settings 1, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 18, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap หลังเฟส YAML.** `unknown_setting_reads` ยังเหลือ `kafka.topics.merchant-update`. YAML ที่ flatten แล้วมี `app.kafka.topics.merchant-update` ไม่ใช่ชื่อที่โค้ดอ่าน. นี่คือคนละ prefix ไม่ใช่คีย์ซ้อนที่ยังไม่ถูกแบน
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 134, YAML 7, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 18 คีย์ เช่น `acm-logger.masking.enable`, `app.clients.daemon.base-url`, `app.clients.daemon.timeout`, `app.clients.daemon.uri.lookup`, `app.kafka.partition.count`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 154 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `MERCHANT/acm-merchant-noti-creator`

ภาษา: Kotlin 109, XML 1, YAML 1. เวลาสแกน 125 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 16, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap หลังเฟส YAML.** รอบแรก `unknown_setting_reads` คือ `spring.redis.password`. ตรวจซ้ำแล้วเป็น 0. `unused_settings` เหลือ 16
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 109, XML 1, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 16 คีย์ เช่น `acm-logger.masking.custom.enable`, `acm-logger.masking.custom.pattern`, `acm-logger.masking.custom.replacePattern`, `acm-logger.masking.enable`, `cloud.aws.region.auto`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 125 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `BIZ/acm-biz-connect-profile`

ภาษา: Kotlin 371, XML 2, CSS 1, YAML 1. เวลาสแกน 331 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 4, undeclared env 0, unused settings 15, เอกสารหลุด 88.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 88 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `get_promo_codes_by_sku_number_id` (name) ใน `docs/testcases.md:684`; `TC_BCP_00687` (name) ใน `docs/testcases.md:684`. ตรวจไฟล์ที่ถูกสแกน 3 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · ยืนยันจาก codemap.** route ที่ mount ยังไม่คลี่ได้ 4 จุด เช่น `AssignMerchantToOrganizationController.assignMerchantToOrganization` ที่ `src/main/kotlin/com/ascendcorp/bizconnect/profile/controller/organization/AssignMerchantToOrganizationController.kt:29`; `GetDeviceListByOrganizationIdV2Controller.getDeviceListByOrganizationId` ที่ `src/main/kotlin/com/ascendcorp/bizconnect/profile/controller/organization/GetDeviceListByOrganizationIdV2Controller.kt:37`. prefix มาจากตัวแปรหรือการ register แบบ dynamic
3. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 371, XML 2, CSS 1, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
4. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
5. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 15 คีย์ เช่น `app.upload-scheduler.schedule.fixed-delay-in-ms`, `app.upload-scheduler.schedule.initial-delay-in-ms`, `application.aws.queue-profile-update`, `auth0.path-url-web-login`, `auth0.user.post-inviter`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 331 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `BIZ/acm-biz-connect-idp-composite`

ภาษา: Kotlin 247, HTML 4, YAML 2, XML 1. เวลาสแกน 192 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 66, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 66 คีย์ เช่น `acm-logger.masking.custom.enable`, `acm-logger.masking.enable`, `application.bizConnectAuditLog.timeout`, `application.connection-manager.max-per-route`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 247, HTML 4, YAML 2, XML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 192 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/acm-recurring-portal-service`

ภาษา: Kotlin 197, XML 2, YAML 1. เวลาสแกน 130 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 48, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 48 คีย์ เช่น `client.core-service.connect-timeout`, `client.core-service.connection-request-timeout`, `client.core-service.endpoints.get-profile-by-reference`, `client.core-service.endpoints.host`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 197, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 130 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AVB/avb-retail-deposit-composite`

ภาษา: Kotlin 984, YAML 6, XML 1, CSS 1. เวลาสแกน 585 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 111, undeclared env 0, unused settings 38, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** route ที่ mount ยังไม่คลี่ได้ 111 จุด เช่น `GetDepositAccountTmnAssetController.getDepositAccountTmnAsset` ที่ `src/main/kotlin/com/ascendcorp/controller/GetDepositAccountTmnAssetController.kt:41`; `GetDestinationAccountsController.getDestinationAccounts` ที่ `src/main/kotlin/com/ascendcorp/controller/GetDestinationAccountsController.kt:37`. prefix มาจากตัวแปรหรือการ register แบบ dynamic
2. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 38 คีย์ เช่น `confp.client.connect-timeout`, `confp.client.label`, `confp.client.profile`, `confp.client.read-timeout`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
3. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 984, YAML 6, XML 1, CSS 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
4. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 585 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `AVB/avb-moneyplus-service`

ภาษา: Kotlin 151, YAML 3, XML 2. เวลาสแกน 129 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 30, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 30 คีย์ เช่น `clients.consent.base-url`, `clients.dep-acct-mgmt.access-key`, `clients.dep-acct-mgmt.base-url`, `clients.dep-master-data.access-key`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 151, YAML 3, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 129 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/avb-retail-deposit-composite`

ภาษา: Kotlin 847, YAML 7, Java 2, XML 1, CSS 1. เวลาสแกน 438 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 103, undeclared env 0, unused settings 29, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** route ที่ mount ยังไม่คลี่ได้ 103 จุด เช่น `GetDestinationAccountsController.getDestinationAccounts` ที่ `src/main/kotlin/com/ascendcorp/controller/GetDestinationAccountsController.kt:37`; `GetLinkedTrueMoneyAccountController.getLinkedTrueMoneyAccount` ที่ `src/main/kotlin/com/ascendcorp/controller/GetLinkedTrueMoneyAccountController.kt:39`. prefix มาจากตัวแปรหรือการ register แบบ dynamic
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 847, YAML 7, Java 2, XML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 29 คีย์ เช่น `default-request-timeout-in-ms`, `money-plus.s3-cdn-pot-logos-full-path`, `s3.bank-logo-path`, `s3.bucket-cdn-url`, `s3.casa-product-logo-path`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 438 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MERCHANT/acm-merchant-notification-creator`

ภาษา: Kotlin 109, XML 1, HTML 1, YAML 1. เวลาสแกน 119 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 19, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 109, XML 1, HTML 1, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 19 คีย์ เช่น `acm-logger.masking.custom.enable`, `acm-logger.masking.custom.pattern`, `acm-logger.masking.custom.replacePattern`, `acm-logger.masking.enable`, `cloud.aws.region.auto`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 119 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `BIZ/acm-biz-connect-helper`

ภาษา: Kotlin 98, YAML 3, XML 2. เวลาสแกน 104 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 17, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 98, YAML 3, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 17 คีย์ เช่น `app.cache.ttl`, `app.clients.baseUrls.biz-connect-profile`, `app.delete_sku.limitNumberOfRecordToDeletePerIteration`, `app.delete_sku.numberOfDays`, `app.rate_limiter_config.create_sku.limitForPeriod`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 104 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `BIZ/acm-biz-connect-report-gw`

ภาษา: Kotlin 25, XML 2, YAML 1. เวลาสแกน 62 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 16, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 25, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 16 คีย์ เช่น `application.acm-biz-connect-idp-composite.base-url`, `application.acm-biz-connect-idp-composite.check-merchant-and-shop-permission-path`, `application.acm-biz-connect-idp-composite.path`, `application.acm-biz-connect-idp-composite.route-id`, `application.acm-biz-connect-profile.base-url`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 62 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AVB/acm-ecatalog-data-service`

ภาษา: Kotlin 288, XML 5, YAML 3, Shell 1. เวลาสแกน 331 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 15, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 288, XML 5, YAML 3, Shell 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 15 คีย์ เช่น `acm-logger.interceptor.level`, `acm-logger.interceptor.request.enable-body`, `acm-logger.interceptor.request.enable-parameter`, `acm-logger.interceptor.response.enable-body`, `acm-tracer.correlation-id.enabled`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 331 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `GAME/acm-game-center-cms`

ภาษา: Kotlin 134, XML 2, CSS 1, YAML 1. เวลาสแกน 119 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 15, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 134, XML 2, CSS 1, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 15 คีย์ เช่น `app.image.base-path.game`, `app.image.base-path.seller`, `app.image.base-path.sku-item`, `app.image.bucket`, `app.image.file-size-limit`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 119 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/acm-merchant-notification-creator`

ภาษา: Kotlin 108, XML 2, YAML 1. เวลาสแกน 94 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 15, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 108, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 15 คีย์ เช่น `cloud.aws.region.auto`, `cloud.aws.region.static`, `cloud.aws.stack.auto`, `outbox.appConfigs.payment_notify_queue.beans.processorBean`, `outbox.appConfigs.payment_notify_queue.retry.max-attempts`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 94 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `FIN/acm-finance-home-service`

ภาษา: Kotlin 60, XML 2, YAML 1. เวลาสแกน 86 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 12, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 60, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 12 คีย์ เช่น `application.connection-manager.max-per-route`, `application.connection-manager.max-total`, `application.default-connect-timeout-in-ms`, `application.default-read-timeout-in-ms`, `application.open-api.max-per-route`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 86 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-merchant-notification-platform`

ภาษา: HTML 340, Kotlin 115, Java 4, YAML 4, XML 3, CSS 2. เวลาสแกน 380 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 12, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** จัดอยู่ในกลุ่ม Kotlin เพราะตัวตรวจอ่าน Kotlin ได้ แม้ไฟล์มากสุดจะเป็น HTML (HTML 340, Kotlin 115, Java 4, YAML 4). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 12 คีย์ เช่น `application.meta-webhook-service.app-id`, `cloud.aws.end-point.uri`, `cloud.aws.region.auto`, `cloud.aws.region.static`, `cloud.aws.stack.auto`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 380 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `GAME/acm-game-api-gateway`

ภาษา: Kotlin 42, XML 2, YAML 1. เวลาสแกน 73 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 11, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 42, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 11 คีย์ เช่น `app.default-system-timeout`, `application.game-center-cms.url`, `application.game-composite.url`, `osm.exchange.destination`, `osm.label`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 73 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `GAME/acm-game-composite`

ภาษา: Kotlin 30, XML 2, CSS 1, YAML 1. เวลาสแกน 61 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 11, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 30, XML 2, CSS 1, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 11 คีย์ เช่น `springdoc.api-docs.enabled`, `springdoc.default-produces-media-type`, `springdoc.packagesToScan`, `springdoc.pathsToMatch`, `springdoc.swagger-ui.defaultModelsExpandDepth`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 61 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-merchant-noti-platform`

ภาษา: Kotlin 112, Java 4, YAML 4, XML 3, Shell 1, HTML 1. เวลาสแกน 126 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 10, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 112, Java 4, YAML 4, XML 3). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 10 คีย์ เช่น `application.meta-webhook-service.app-id`, `cloud.aws.region.auto`, `cloud.aws.stack.auto`, `outbox.appConfigs.payment_notified_queue.beans.dlqProcessorBean`, `outbox.appConfigs.payment_notified_queue.beans.processorBean`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 126 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `Saving/acm-saving-trans-service`

ภาษา: Kotlin 29, XML 2, YAML 1. เวลาสแกน 68 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 10, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 29, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 10 คีย์ เช่น `springdoc.api-docs.enabled`, `springdoc.default-produces-media-type`, `springdoc.packagesToScan`, `springdoc.pathsToMatch`, `springdoc.swagger-ui.defaultModelsExpandDepth`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 68 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/acm-merchant-noti-platform`

ภาษา: Kotlin 112, Java 4, YAML 4, XML 3, HTML 1. เวลาสแกน 102 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 10, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 112, Java 4, YAML 4, XML 3). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 10 คีย์ เช่น `application.meta-webhook-service.app-id`, `cloud.aws.region.auto`, `cloud.aws.stack.auto`, `outbox.appConfigs.payment_notified_queue.beans.dlqProcessorBean`, `outbox.appConfigs.payment_notified_queue.beans.processorBean`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 102 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `BIZ/partner-registration-in-gateway`

ภาษา: Kotlin 95, XML 2, YAML 1. เวลาสแกน 112 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 8, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 95, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 8 คีย์ เช่น `application.b2b-authorizer-service.url`, `application.biz-connect-idp-composite.url`, `application.biz-connect-payment.url`, `application.biz-connect-profile.url`, `application.health.url`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 112 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `Partner/partner-registration-in-gateway`

ภาษา: Kotlin 97, XML 2, YAML 1. เวลาสแกน 105 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 8, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 97, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 8 คีย์ เช่น `application.b2b-authorizer-service.url`, `application.biz-connect-idp-composite.url`, `application.biz-connect-payment.url`, `application.biz-connect-profile.url`, `application.health.url`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 105 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AVB/avb-fixed-deposit-service`

ภาษา: Kotlin 4, YAML 3, XML 2. เวลาสแกน 88 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 7, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 4, YAML 3, XML 2). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 7 คีย์ เช่น `correlation-prefix`, `info.build.artifact`, `info.build.description`, `info.build.groupId`, `info.build.name`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 88 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `BIZ/acm-biz-connect-audit`

ภาษา: Kotlin 53, Java 3, XML 2, YAML 1. เวลาสแกน 99 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 1, undeclared env 0, unused settings 6, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** route ที่ mount ยังไม่คลี่ได้ 1 จุด เช่น `GetLatestUserInfoController.getLatestUserInfoMessage` ที่ `src/main/kotlin/com/ascendcorp/bizconnect/audit/controller/GetLatestUserInfoController.kt:31`. prefix มาจากตัวแปรหรือการ register แบบ dynamic
2. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 53, Java 3, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 6 คีย์ เช่น `application.endpoint.health.show-details`, `application.health.circuitbreakers.enabled`, `application.health.ratelimiters.enabled`, `cloud.aws.end-point.uri`, `cloud.aws.region.auto`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 99 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `Saving/acm-saving-eks-in-gateway`

ภาษา: Kotlin 24, XML 2, YAML 1. เวลาสแกน 72 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 2, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 24, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 2 คีย์ เช่น `app.default-saving-service-timeout`, `app.default-system-timeout`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 72 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AVB/avb-draco-utility-job-robot`

ภาษา: Shell 2, XML 1, Kotlin 1. เวลาสแกน 64 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** จัดอยู่ในกลุ่ม Kotlin เพราะมีซอร์ส Kotlin แม้ไฟล์มากสุดจะเป็น Shell (Shell 2, XML 1, Kotlin 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
3. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
4. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 64 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `BIZ/acm-partner-registration-service`

ภาษา: Kotlin 96, XML 2, YAML 1. เวลาสแกน 117 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ภาษาหลักคือ Kotlin (Kotlin 96, XML 2, YAML 1). codemap อ่าน `@RequestMapping` / `@GetMapping` และ `@Value` ได้ และ flatten คีย์ YAML ซ้อน รวมถึงอ่าน `application*.yml` ที่ถูก gitignore. ฟิลด์ของ `@ConfigurationProperties` นับเป็นผู้อ่าน. `unknown_setting_reads` ที่เหลือคือชื่อที่ไม่ตรงกับ YAML หรือคีย์ที่ปลั๊กอินเขียนตอน build
2. **ปานกลาง · แนะนำ.** repo นี้แทบไม่มีชั้น UI. `--check` จึงไม่เห็น fetch ของหน้าเว็บ. ต้องรันคู่กับ repo `*-ui` / `*-web` / mini-app ที่เรียกบริการนี้
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 117 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

## TypeScript

35 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `BIZ/acm-biz-connect-staff-management-cypress`

ภาษา: TypeScript 10, Gherkin 5, JavaScript 4, Shell 3, HTML 2, XML 1. เวลาสแกน 99 ms. error หลัก: unmapped 46, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 46 จุดในชุดทดสอบ เช่น `/api/v1/idp/users/create` ที่ `cypress/keywords/APIStaffManagementKeywords.ts:64`; `/api/v1/idp/users/create` ที่ `cypress/keywords/APIStaffManagementKeywords.ts:132`; `/api/v2/` ที่ `cypress/keywords/CommonKeywords.ts:17`. URL พวกนี้อยู่ในไคลเอนต์ทดสอบ คนละ repo กับเซิร์ฟเวอร์ จึงไม่มี route ให้จับคู่. ใส่ baseline ใน `.codemap.toml` หรือตัดโฟลเดอร์ทดสอบออกจากสัญญาของแอป
2. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
3. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 10, Gherkin 5, JavaScript 4, Shell 3). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
4. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
5. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
8. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 99 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `OAG/acm-oag-mini-app`

ภาษา: TypeScript 111, JavaScript 13, CSS 1. เวลาสแกน 135 ms. error หลัก: unmapped 22, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 22 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `POST /api/v1/payments/verifications` ที่ `src/apis/oag-gateway.js:8`; `POST /api/v1/payments/confirmation` ที่ `src/apis/oag-gateway.js:32`; `POST /api/v1/create-cashout` ที่ `src/apis/oag-gateway.js:56`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 111, JavaScript 13, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 135 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `TEST/acm-irs-wallet-mini-app`

ภาษา: TypeScript 164, CSS 33, JavaScript 6. เวลาสแกน 192 ms. error หลัก: unmapped 15, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 15 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `/api/v1/user/profile` ที่ `app/clients/irs-wallet-service/constants/irs-wallet-service-constants.ts:2`; `/api/v1/user/balance` ที่ `app/clients/irs-wallet-service/constants/irs-wallet-service-constants.ts:3`; `/api/v2/irs/transfer/verify` ที่ `app/clients/irs-wallet-service/constants/irs-wallet-service-constants.ts:4`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 164, CSS 33, JavaScript 6). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 192 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `AI/DevTool`

ภาษา: TypeScript 23, HTML 1, Shell 1, CSS 1. เวลาสแกน 96 ms. error หลัก: unmapped 5, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 5 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `/api/simulate?status=200&delay=100` ที่ `src/components/ApiTester/index.tsx:52`; `POST /api/proxy` ที่ `src/components/ApiTester/index.tsx:209`; `GET /api/webhook/${sessionId}/events` ที่ `src/components/WebhookTester/index.tsx:137`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · ยืนยันจาก codemap.** origin ของ API ยังเป็นนิพจน์ ไม่ใช่สตริงคงที่ 2 จุด เช่น `/api/simulate?${params.toString()}` ที่ `src/components/HttpStatusSimulator/index.tsx:64`; `/api/webhook/${sessionId}` ที่ `src/components/WebhookTester/index.tsx:122`. `--check` จับคู่ path ไม่ได้จนกว่า base URL จะเป็นลิเทอรัลหรือ proxy prefix
3. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Vite (TypeScript 23, HTML 1, Shell 1, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
4. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 96 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `TEST/crypto`

ภาษา: TypeScript 64, Kotlin 15, Python 14, HTML 7, JavaScript 7, CSS 4. เวลาสแกน 165 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 144, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap หลังเฟส TanStack.** รอบแรก `unmapped_fetches` 4 จุดรอบ `fetchServerSentEvents('/api/resume-chat')` ที่ `tstack/src/lib/resume-ai-hook.ts:10` และ `:17` และถูกสมมติเป็น GET ทั้งที่ `createFileRoute('/api/resume-chat')` ที่ `tstack/src/routes/api.resume-chat.ts:15` มี handler `POST`. ตรวจซ้ำแล้ว unmapped เป็น 0 และไม่มี `method_mismatches` เพราะการเรียกนี้ไม่ได้ถูกตีความเป็น GET
2. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 144 คีย์ เช่น `application.account-balance.request-time-out-in-ms`, `application.agent-admin.max-per-route`, `application.agent-admin.url`, `application.asset.url`. คีย์มาจาก `src/main/resources/application.yml` ของส่วน Kotlin. ฟิลด์ที่ตัวตรวจเดินถึงถูกหักแล้ว ส่วนที่เหลือยังไม่มีผู้อ่านในไฟล์ที่เห็น
3. **ปานกลาง · แนะนำ.** ต้นไม้มีหลายชั้น (TypeScript 64, Kotlin 15, Python 14, HTML 7). `tstack/` เป็น TanStack Start บน Vite, ส่วน `feed/` กับ `rythm/` เป็น Next. codemap จับทั้ง route ของ Next และ `createFileRoute`
4. **ปานกลาง · แนะนำ.** มีเซิร์ฟเวอร์ใน repo นี้ทั้ง file route ของ TanStack และบริการ Kotlin (`pom.xml`, `application.yml`). รายการ `/api/resume-chat` เป็นสัญญาในต้นไม้เดียวกัน
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 0 ไฟล์ จึงยังไม่มีที่ให้ `--check-docs` ยึด. ถ้าจะให้เอเจนต์ใช้คำสั่ง codemap ให้เพิ่ม `AGENTS.md` หรือ `CLAUDE.md` ก่อน
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 165 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `FIN/acm-finance-home-ui`

ภาษา: TypeScript 82, JavaScript 8, CSS 8. เวลาสแกน 98 ms. error หลัก: unmapped 4, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 4 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `POST /api/log/sendLog` ที่ `src/apis/finance-home.js:4`; `POST /api/log/sendLogRequestBraze` ที่ `src/apis/finance-home.js:24`; `POST /api/log/sendLogResponseBraze` ที่ `src/apis/finance-home.js:44`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 82, JavaScript 8, CSS 8). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 98 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `AI/FeedAgent`

ภาษา: TypeScript 45, Python 16, JavaScript 9, CSS 1. เวลาสแกน 124 ms. error หลัก: unmapped 2, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 4, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 2 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `/api/orchestrate/:path*` ที่ `next.config.mjs:24`; `/api/orchestrate/:path*` ที่ `next.config.mjs:25`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `FEED_AGENT_LEADGEN_DIR`, `FEED_AGENT_LOG_DIR`, `NODE_TLS_REJECT_UNAUTHORIZED`, `VITEST`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
3. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 45, Python 16, JavaScript 9, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
4. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
5. **ปานกลาง · ยืนยันจาก codemap.** คีย์ใน env example ที่ไม่เจอผู้อ่าน: `LOG_LEVEL`, `PORT`, `WEBHOOK_URL`
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 124 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `BIZ/acm-partner-reg-backoffice-ui-playwright`

ภาษา: TypeScript 40, JavaScript 14, Gherkin 11, CSS 10, HTML 8, XML 2. เวลาสแกน 97 ms. error หลัก: unmapped 2, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 2 จุดในชุดทดสอบ เช่น `/api/internal/v1/organization` ที่ `keywords/api/apiKeyword.ts:14`; `/api/internal/v1/organization` ที่ `keywords/api/apiKeyword.ts:48`. URL พวกนี้อยู่ในไคลเอนต์ทดสอบ คนละ repo กับเซิร์ฟเวอร์ จึงไม่มี route ให้จับคู่. ใส่ baseline ใน `.codemap.toml` หรือตัดโฟลเดอร์ทดสอบออกจากสัญญาของแอป
2. **ปานกลาง · ยืนยันจาก codemap.** origin ของ API ยังเป็นนิพจน์ ไม่ใช่สตริงคงที่ 7 จุด เช่น `/api/internal/v1/sku-number` ที่ `keywords/api/apiKeyword.ts:81`; `/api/internal/v1/promo-codes/sku-number` ที่ `keywords/api/apiKeyword.ts:99`. `--check` จับคู่ path ไม่ได้จนกว่า base URL จะเป็นลิเทอรัลหรือ proxy prefix
3. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
4. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 40, JavaScript 14, Gherkin 11, CSS 10). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
5. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
6. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
7. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
8. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
9. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
10. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 97 ms

### `AI/FineTune`

ภาษา: TypeScript 249, Python 200, Shell 67, XML 18, Kotlin 15, JavaScript 12. เวลาสแกน 972 ms. error หลัก: unmapped 1, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 12, unused settings 0, เอกสารหลุด 3.

1. **ยาก · ยืนยันจาก codemap หลังเฟส origin.** `unmapped_fetches` 1 จุด ที่ `server/ollamaClient.js:2` รายงานเป็น `POST http://localhost:11434/api/generate`. origin ไม่ถูกตัดแล้ว และยังไม่มี route ของ Ollama ใน repo นี้
2. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 3 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `export_gguf` (name) ใน `AGENTS.md:156`; `quantize_gguf` (name) ใน `AGENTS.md:157`. ตรวจไฟล์ที่ถูกสแกน 1 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
3. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `BENCH_K6_BIN_PATH`, `CONVERTED_MODEL`, `DEV`, `EMBEDDING_MODEL_PATH`, `FINETUNE_API_PORT`, `GITHUB_STEP_SUMMARY`, `HF_DATASETS_CACHE`, `HF_HUB_DISABLE_TELEMETRY`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
4. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Vite (TypeScript 249, Python 200, Shell 67, XML 18). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
5. **ปานกลาง · แนะนำ.** จุด unmapped จุดเดียวเป็นไคลเอนต์ของ Ollama ที่ `http://localhost:11434/api/generate`. โปรเจกต์มี Python จำนวนมากและอ่าน `FINETUNE_API_PORT` ให้อ่านเส้นนั้นแยกจากเส้น Ollama
6. **ปานกลาง · ยืนยันจาก codemap.** คีย์ใน env example ที่ไม่เจอผู้อ่าน: `VITE_PUBLIC_SERVER_ORIGIN`
7. **ปานกลาง · ยืนยันจาก codemap.** fetch ที่ตรง proxy ของ Vite/dev server 1 จุด จึงถูกย่อเป็น info เช่น `GET /api/fine-tune/commands` ที่ `src/App.jsx:195`. ตรวจว่าปลายทาง proxy ยังชี้ถูกเซิร์ฟเวอร์
8. **ง่าย · แนะนำ.** มี `pyproject.toml` แต่ยังไม่เห็น `[tool.codemap]`. ใส่บล็อกนี้ได้ถ้าต้องการตั้งค่าโดยไม่เพิ่มไฟล์ใหม่
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 972 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `GAME/acm-game-mini-app`

ภาษา: TypeScript 151, JavaScript 2, Shell 1, YAML 1, CSS 1. เวลาสแกน 153 ms. error หลัก: unmapped 1, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 1 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `/api/env?${query}` ที่ `src/hooks/use-public-env.ts:10`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 151, JavaScript 2, Shell 1, YAML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 153 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `MYPOLICY/acm-my-policy-mini-app`

ภาษา: TypeScript 363, JavaScript 5, CSS 1. เวลาสแกน 354 ms. error หลัก: unmapped 1, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 1 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `/api/env?${query}` ที่ `src/hooks/use-public-env.ts:10`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 363, JavaScript 5, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 354 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `draco-watchdog`

ภาษา: TypeScript 102, JavaScript 2, CSS 1. เวลาสแกน 128 ms. error หลัก: unmapped 1, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 1 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `/api/env?${query}` ที่ `src/hooks/use-public-env.ts:10`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 102, JavaScript 2, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 128 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `trading-bot-ui-explorer`

ภาษา: TypeScript 68, JavaScript 1, CSS 1. เวลาสแกน 78 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 7.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 7 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `send_message` (name) ใน `AGENTS.md:15`; `supabase/migrations/` (path) ใน `AGENTS.md:18`. ตรวจไฟล์ที่ถูกสแกน 1 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Vite (TypeScript 68, JavaScript 1, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · ยืนยันจาก codemap.** fetch ที่ตรง proxy ของ Vite/dev server 2 จุด จึงถูกย่อเป็น info เช่น `GET /api/status` ที่ `src/lib/mt5-api.ts:522`; `GET /api/candles?symbol=${encodeURIComponent(symbol)}&timeframe=${encodeURIComponent(timeframe)}&limit=40` ที่ `src/lib/mt5-api.ts:597`. ตรวจว่าปลายทาง proxy ยังชี้ถูกเซิร์ฟเวอร์
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 78 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `AI/ChatBot`

ภาษา: TypeScript 7. เวลาสแกน 60 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 3, unused settings 0, เอกสารหลุด 2.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 2 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `merchant_company_infos` (name) ใน `AGENTS.md:82`; `address_infos` (name) ใน `AGENTS.md:82`. ตรวจไฟล์ที่ถูกสแกน 1 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `DATABASE_MAPI_HOST`, `GRAPH_JSON_PATH`, `GRAPH_REPORT_PATH`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
3. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 7). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
4. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 60 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `ADMIN/acm-merchant-mgt-web`

ภาษา: TypeScript 157, CSS 5, JavaScript 2, YAML 1, HTML 1. เวลาสแกน 161 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 1, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `VITE_HOST_APP_URL`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Vite (TypeScript 157, CSS 5, JavaScript 2, YAML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 161 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `AI/BotAgent`

ภาษา: TypeScript 45, Shell 2, JavaScript 1, CSS 1. เวลาสแกน 100 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 45, Shell 2, JavaScript 1, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 100 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AI/BrowserOs`

ภาษา: TypeScript 41, HTML 1, CSS 1. เวลาสแกน 67 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Vite (TypeScript 41, HTML 1, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 67 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AI/MiniPos`

ภาษา: TypeScript 34, CSS 2, YAML 1, HTML 1, JavaScript 1. เวลาสแกน 238 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Vite (TypeScript 34, CSS 2, YAML 1, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 5 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
5. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 238 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AI/ServicePortal`

ภาษา: TypeScript 213, YAML 14, JavaScript 3, Shell 2, HTML 1, CSS 1. เวลาสแกน 398 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 7, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `EDITOR`, `HTTPS_PROXY`, `HTTP_PROXY`, `JAVA_HOME`, `SHELL`, `TERMINAL`, `VISUAL`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 213, YAML 14, JavaScript 3, Shell 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 1 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 398 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AI/ServicePortalX`

ภาษา: TypeScript 74, JavaScript 22, YAML 12, Shell 3, CSS 1. เวลาสแกน 333 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 5, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `JAVA_HOME`, `ROBOT_ENVS`, `ROBOT_PYENV_DIR`, `ROBOT_PYTHON_ENV`, `SHELL`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 74, JavaScript 22, YAML 12, Shell 3). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 1 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 333 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AI/feed`

ภาษา: TypeScript 7, JavaScript 2, CSS 1. เวลาสแกน 65 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 7, JavaScript 2, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 2 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
5. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 65 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `GAME/acm-game-mini-app-test`

ภาษา: TypeScript 18, Gherkin 7, JavaScript 3, Shell 2, XML 1, HTML 1. เวลาสแกน 69 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 18, Gherkin 7, JavaScript 3, Shell 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 69 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `GAME/acm-game-topup-web-playwright`

ภาษา: TypeScript 82, Gherkin 61, Shell 4, JavaScript 1. เวลาสแกน 179 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 82, Gherkin 61, Shell 4, JavaScript 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 179 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `INSURANCE/acm-admin-portal-web-playwright`

ภาษา: TypeScript 7, JavaScript 3, Shell 2, Gherkin 1, XML 1, HTML 1. เวลาสแกน 58 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 7, JavaScript 3, Shell 2, Gherkin 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 58 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `INSURANCE/acm-insurance-rc-web`

ภาษา: TypeScript 138, CSS 2, HTML 1. เวลาสแกน 113 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 1, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `DEV`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Vite (TypeScript 138, CSS 2, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 113 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `INSURANCE/acm-insurance-rc-web-playwright`

ภาษา: TypeScript 27, Shell 4, Gherkin 2, HTML 1, XML 1, JavaScript 1. เวลาสแกน 78 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 27, Shell 4, Gherkin 2, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 78 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `MERCHANT/acm-admin-portal-web`

ภาษา: TypeScript 56, JavaScript 5, CSS 2, YAML 1, HTML 1. เวลาสแกน 81 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 12, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `VITE_ADMIN_PORTAL_MF_URL`, `VITE_ALIPAY_BACKOFFICE_URL`, `VITE_AMLO_PORTAL_URL`, `VITE_APPLEPAY_REPORT_URL`, `VITE_APP_ENV`, `VITE_BANK_PORTAL_URL`, `VITE_CLIENT_MANAGEMENT_URL`, `VITE_DEDUCTION_URL`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Vite (TypeScript 56, JavaScript 5, CSS 2, YAML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ปานกลาง · ยืนยันจาก codemap.** คีย์ใน env example ที่ไม่เจอผู้อ่าน: `VITE_REMOTE_URL`
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 81 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `MERCHANT/acm-backoffice-core-ui-playwright`

ภาษา: TypeScript 8, Shell 2, HTML 1. เวลาสแกน 63 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 8, Shell 2, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 63 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `MERCHANT/merchant-structure`

ภาษา: JavaScript 5, TypeScript 5, CSS 3, HTML 1. เวลาสแกน 56 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (JavaScript 5, TypeScript 5, CSS 3, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 56 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MYPOLICY/acm-lending-dashboard-tmw-fe`

ภาษา: TypeScript 331, HTML 1, JavaScript 1. เวลาสแกน 360 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 331, HTML 1, JavaScript 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 360 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `OAG/acm-oag-mini-app-playwright`

ภาษา: TypeScript 19, Gherkin 6, JavaScript 3, HTML 2, Shell 2. เวลาสแกน 71 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 19, Gherkin 6, JavaScript 3, HTML 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 71 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `PERF/acm-performance-reservation-view`

ภาษา: TypeScript 93, CSS 3, HTML 1, JavaScript 1. เวลาสแกน 114 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Node/SPA (TypeScript 93, CSS 3, HTML 1, JavaScript 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `ENVIRONMENT`
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 114 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `TEST/Camera`

ภาษา: TypeScript 4, JavaScript 1, Python 1. เวลาสแกน 61 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** origin ของ API ยังเป็นนิพจน์ ไม่ใช่สตริงคงที่ 1 จุด เช่น `POST /api/ocr` ที่ `app/page.tsx:100`. `--check` จับคู่ path ไม่ได้จนกว่า base URL จะเป็นลิเทอรัลหรือ proxy prefix
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 4, JavaScript 1, Python 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 1 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
6. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 61 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `TEST/acm-biz-connect-staff-management`

ภาษา: TypeScript 133, CSS 36, JavaScript 10, HTML 2, Python 1. เวลาสแกน 429 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** origin ของ API ยังเป็นนิพจน์ ไม่ใช่สตริงคงที่ 28 จุด เช่น `GET /api/v2/users/${userId}` ที่ `src/backend/axios/Auth0Axios.ts:48`; `GET /api/v2/users` ที่ `src/backend/axios/Auth0Axios.ts:52`. `--check` จับคู่ path ไม่ได้จนกว่า base URL จะเป็นลิเทอรัลหรือ proxy prefix
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Next.js (TypeScript 133, CSS 36, JavaScript 10, HTML 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 1 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
6. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 429 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `WhyYouKnow`

ภาษา: TypeScript 14, Python 5, Shell 4, HTML 1, JavaScript 1, CSS 1. เวลาสแกน 285 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 5, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `BACKEND_URL`, `DATABASE_URL`, `DB_SOCKET`, `INSTANCE_CONNECTION_NAME`, `TRUSTED_PROXIES`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น TypeScript แนว Vite (TypeScript 14, Python 5, Shell 4, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 285 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

## JavaScript

28 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `Saving/acm-saving-ui`

ภาษา: JavaScript 245, SCSS 22, HTML 2, TypeScript 2, CSS 1. เวลาสแกน 271 ms. error หลัก: unmapped 32, unknown settings 0, missing DOM 1. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `missing_dom_ids` 1 ตัว เช่น `#dummy_id` ที่ `src/Pages/DashboardContainer.js:163`. JS หรือ HTMX อ้าง id ที่ไม่มีในเทมเพลตที่ codemap มองเห็น
2. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 32 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `GET /api/open/accounts` ที่ `src/api/NDIDAccountAPI.js:6`; `/api/open/v2/ndid/accounts` ที่ `src/api/NDIDAccountAPI.js:26`; `GET /api/open/ndid/tickets` ที่ `src/api/NDIDTicketAPI.js:5`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
3. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 245, SCSS 22, HTML 2, TypeScript 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
4. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
5. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
6. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `endpoint`, `notifyBackFromTmnNativeFlow`
7. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
8. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
9. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
10. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 271 ms

### `BIZ/acm-biz-connect-report-web`

ภาษา: JavaScript 110, CSS 26, TypeScript 21, SCSS 2. เวลาสแกน 186 ms. error หลัก: unmapped 23, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 23 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `GET /api/acm-biz-connect-idp-composite/api/v1/organization/${organizationId}/merchant?${params}` ที่ `src/apis/biz-connect-idp-composite.js:12`; `GET /api/acm-biz-connect-idp-composite/api/v1/organization/shops?${params}` ที่ `src/apis/biz-connect-idp-composite.js:38`; `GET /api/acm-biz-connect-idp-composite/api/v1/organization/${organizationId}/employees/${employeeId}/branches` ที่ `src/apis/biz-connect-idp-composite.js:65`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Next.js (JavaScript 110, CSS 26, TypeScript 21, SCSS 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 186 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `BIZ/biz-connect-admin-web`

ภาษา: JavaScript 97, SCSS 12, CSS 1. เวลาสแกน 121 ms. error หลัก: unmapped 13, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 13 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `GET /api/user` ที่ `lib/useUser.js:8`; `/api/logout` ที่ `src/constants/vars.js:27`; `GET /api/logout` ที่ `src/layouts/NavLeft.js:20`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ปานกลาง · ยืนยันจาก codemap.** origin ของ API ยังเป็นนิพจน์ ไม่ใช่สตริงคงที่ 8 จุด เช่น `/api/authorize` ที่ `src/pages/auth/devices-management/index.js:15`; `/api/authorize` ที่ `src/pages/auth/staff-management/index.js:48`. `--check` จับคู่ path ไม่ได้จนกว่า base URL จะเป็นลิเทอรัลหรือ proxy prefix
3. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Next.js (JavaScript 97, SCSS 12, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
4. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
5. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 121 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `TEST/acm-financial-backoffice-ui-eks`

ภาษา: JavaScript 125, XML 2, YAML 2, HTML 2, CSS 2, Java 2. เวลาสแกน 230 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 6. info: unresolved routes 0, undeclared env 0, unused settings 4, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `missing_dom_ids` 6 ตัว เช่น `#id_order_from_date` ที่ `frontend-app/src/containers/OrderTransactionPage.js:405`, `#id_order_to_date` ที่ `frontend-app/src/containers/OrderTransactionPage.js:406`, `#merchant_name` ที่ `frontend-app/src/containers/TransactionPage.js:377`. JS หรือ HTMX อ้าง id ที่ไม่มีในเทมเพลตที่ codemap มองเห็น
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 125, XML 2, YAML 2, HTML 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อลงท้าย `-eks` มักเป็นคู่ของ repo เดิม. เทียบสัญญา route/env กับตัวที่ไม่ติด `-eks` หลังย้ายคลัสเตอร์
5. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 4 คีย์ เช่น `info.build.artifact`, `info.build.description`, `info.build.name`, `info.build.version`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
6. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `jQuery`, `menu_click`
7. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
8. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
9. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
10. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 230 ms

### `PERF/acm-performance-scripts`

ภาษา: HTML 1515, JavaScript 260, Shell 43, XML 38, CSS 35, SCSS 17. เวลาสแกน 5659 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 6. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `missing_dom_ids` 6 ตัว เช่น `#ffin` ที่ `apache-jmeter-3.1-clean/bin/report-template/sbadmin2-1.0.7/bower_components/datatables-plugins/filtering/row-based/range_dates.js:23`, `#fini` ที่ `apache-jmeter-3.1-clean/bin/report-template/sbadmin2-1.0.7/bower_components/datatables-plugins/filtering/row-based/range_dates.js:22`, `#max` ที่ `apache-jmeter-3.1-clean/bin/report-template/sbadmin2-1.0.7/bower_components/datatables/media/js/jquery.dataTables.js:13795`. JS หรือ HTMX อ้าง id ที่ไม่มีในเทมเพลตที่ codemap มองเห็น
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (HTML 1515, JavaScript 260, Shell 43, XML 38). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 5659 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MERCHANT/acm-backoffice-core-ui-cypress`

ภาษา: JavaScript 6, HTML 3, Shell 2, Gherkin 1, XML 1, CSS 1. เวลาสแกน 54 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 4. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `missing_dom_ids` 4 ตัว เช่น `#idp-management` ที่ `cypress/keywords/features/LoginKeywords.js:271`, `#organization-list` ที่ `cypress/keywords/features/LoginKeywords.js:273`, `#organization-upload` ที่ `cypress/keywords/features/LoginKeywords.js:272`. JS หรือ HTMX อ้าง id ที่ไม่มีในเทมเพลตที่ codemap มองเห็น
2. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
3. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 6, HTML 3, Shell 2, Gherkin 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
4. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
5. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
8. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 54 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `ADMIN/acm-admin-portal-core`

ภาษา: JavaScript 3. เวลาสแกน 54 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 1. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `missing_dom_ids` 1 ตัว เช่น `#single-spa-layout` ที่ `src/admin-portal-root-config.js:9`. JS หรือ HTMX อ้าง id ที่ไม่มีในเทมเพลตที่ codemap มองเห็น
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 3). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 54 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MERCHANT/acm-merchant-backoffice-ui-eks`

ภาษา: JavaScript 250, YAML 22, HTML 5, CSS 5, Shell 4, Java 4. เวลาสแกน 1459 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 17, เอกสารหลุด 14.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 14 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `actions/` (path) ใน `AGENTS.md:5`; `components/` (path) ใน `AGENTS.md:5`. ตรวจไฟล์ที่ถูกสแกน 1 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 250, YAML 22, HTML 5, CSS 5). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** ชื่อลงท้าย `-eks` มักเป็นคู่ของ repo เดิม. เทียบสัญญา route/env กับตัวที่ไม่ติด `-eks` หลังย้ายคลัสเตอร์
5. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 17 คีย์ เช่น `app.ALIPAY_ACQUIRER_ID`, `app.API_URL`, `app.EXCEL.CONTRACT.INFO`, `app.EXCEL.CONTRACT.WARNING`, `app.EXCEL.EDD.INFO`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
6. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `backOffice`, `menu_click`
7. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
8. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 1459 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `MERCHANT/acm-backoffice-core-ui`

ภาษา: YAML 18, JavaScript 12, Shell 7, Java 7, Python 4, HTML 3. เวลาสแกน 111 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 21, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (YAML 18, JavaScript 12, Shell 7, Java 7). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 21 คีย์ เช่น `app.info.buildInfo.artifact`, `app.info.buildInfo.group`, `app.info.buildInfo.name`, `app.info.buildInfo.version`, `keycloakClient.keycloak.auth-server-url`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `set_active_menu`
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
8. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 111 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `MERCHANT/acm-backoffice-core-ui-eks`

ภาษา: YAML 18, JavaScript 12, Shell 7, Java 7, Python 4, HTML 2. เวลาสแกน 114 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 21, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (YAML 18, JavaScript 12, Shell 7, Java 7). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อลงท้าย `-eks` มักเป็นคู่ของ repo เดิม. เทียบสัญญา route/env กับตัวที่ไม่ติด `-eks` หลังย้ายคลัสเตอร์
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 21 คีย์ เช่น `app.info.buildInfo.artifact`, `app.info.buildInfo.group`, `app.info.buildInfo.name`, `app.info.buildInfo.version`, `keycloakClient.keycloak.auth-server-url`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `set_active_menu`
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
8. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 114 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `TEST/acm-merchant-backoffice-ui-eks`

ภาษา: JavaScript 222, YAML 22, Shell 4, Java 4, XML 1, HTML 1. เวลาสแกน 325 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 17, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 222, YAML 22, Shell 4, Java 4). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อลงท้าย `-eks` มักเป็นคู่ของ repo เดิม. เทียบสัญญา route/env กับตัวที่ไม่ติด `-eks` หลังย้ายคลัสเตอร์
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 17 คีย์ เช่น `app.ALIPAY_ACQUIRER_ID`, `app.API_URL`, `app.EXCEL.CONTRACT.INFO`, `app.EXCEL.CONTRACT.WARNING`, `app.EXCEL.EDD.INFO`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `backOffice`, `menu_click`
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
8. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 325 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `MERCHANT/acm-merchant-backoffice-ui`

ภาษา: JavaScript 228, YAML 22, Shell 4, HTML 4, CSS 4, Java 4. เวลาสแกน 331 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 14, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 228, YAML 22, Shell 4, HTML 4). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 14 คีย์ เช่น `app.ALIPAY_ACQUIRER_ID`, `app.API_URL`, `app.EXCEL.CONTRACT.INFO`, `app.EXCEL.CONTRACT.WARNING`, `app.EXCEL.EDD.INFO`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `backOffice`, `menu_click`
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
8. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 331 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `BIZ/acm-merchant-portal-ui`

ภาษา: JavaScript 63, Java 20, HTML 16, CSS 8, XML 3, YAML 2. เวลาสแกน 132 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 1, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 63, Java 20, HTML 16, CSS 8). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 1 คีย์ เช่น `default-request-timeout-in-ms`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 132 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `MERCHANT/acm-merchant-notification-backoffice-ui`

ภาษา: JavaScript 104, YAML 6, Java 3, HTML 2, CSS 2, XML 1. เวลาสแกน 144 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 1, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 104, YAML 6, Java 3, HTML 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
4. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 1 คีย์ เช่น `app.API_URL`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
5. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `backOffice`, `menu_click`
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
8. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 144 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `AI/AIDashboard`

ภาษา: JavaScript 12, CSS 2, HTML 1. เวลาสแกน 62 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Vite (JavaScript 12, CSS 2, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 1 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 62 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AI/WorldSim`

ภาษา: JavaScript 16, HTML 1. เวลาสแกน 91 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 16, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 1 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 91 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `BIZ/acm-biz-connect-report-web-cypress`

ภาษา: JavaScript 17, Gherkin 6, Shell 3. เวลาสแกน 79 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 17, Gherkin 6, Shell 3). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 79 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `BIZ/acm-mockserver-data`

ภาษา: JavaScript 15, Shell 6, XML 1. เวลาสแกน 1402 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 15, Shell 6, XML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 1402 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `BIZ/acm-partner-reg-backoffice-ui`

ภาษา: JavaScript 129, TypeScript 5, SCSS 2, HTML 1, Shell 1, CSS 1. เวลาสแกน 166 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 129, TypeScript 5, SCSS 2, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
4. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `jQuery`, `menu_click`
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 166 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `BIZ/acm-tmn-th-eks-partner-mock`

ภาษา: JavaScript 35, Shell 2. เวลาสแกน 286 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 35, Shell 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 286 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `Games/MyGames`

ภาษา: JavaScript 9, HTML 1, Python 1, CSS 1. เวลาสแกน 188 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Vite (JavaScript 9, HTML 1, Python 1, CSS 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 1 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 188 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-merchant-backoffice-ui-cypress`

ภาษา: JavaScript 34, Gherkin 9. เวลาสแกน 83 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 34, Gherkin 9). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 83 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `MERCHANT/acm-tmn-th-eks-tester-mock`

ภาษา: JavaScript 123, CSS 8, Shell 5, Python 1. เวลาสแกน 2390 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 123, CSS 8, Shell 5, Python 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 2390 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MOCK/acm-tmn-th-eks-tester-mock`

ภาษา: JavaScript 123, CSS 8, Shell 5, Python 1. เวลาสแกน 2238 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 123, CSS 8, Shell 5, Python 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 2238 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MYPOLICY/tmn-open-api-karate`

ภาษา: Gherkin 5, JavaScript 2, Shell 2, XML 1, YAML 1. เวลาสแกน 53 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (Gherkin 5, JavaScript 2, Shell 2, XML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
3. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
4. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 53 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `Saving/acm-saving-ui-cypress`

ภาษา: JavaScript 41, Gherkin 30, Shell 4. เวลาสแกน 116 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · ยืนยันจาก codemap.** origin ของ API ยังเป็นนิพจน์ ไม่ใช่สตริงคงที่ 16 จุด เช่น `/api/open/tickets` ที่ `cypress/keywords/pages/CommonPage.js:175`; `/api/open/ndid/tickets` ที่ `cypress/keywords/pages/CommonPage.js:190`. `--check` จับคู่ path ไม่ได้จนกว่า base URL จะเป็นลิเทอรัลหรือ proxy prefix
2. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
3. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 41, Gherkin 30, Shell 4). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
4. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
5. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
6. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
7. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
8. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 116 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `Saving/acm-tmn-th-eks-saving-mock`

ภาษา: JavaScript 7, Shell 2. เวลาสแกน 159 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 7, Shell 2). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 159 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `TEST/alipay-backoffice-ui`

ภาษา: JavaScript 306, CSS 7, HTML 1. เวลาสแกน 458 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชั้นหน้าเป็น JavaScript แนว Node/SPA (JavaScript 306, CSS 7, HTML 1). codemap จับ `fetch` / Axios / route ของ Next ได้ เมื่อ URL เป็นสตริงลิเทอรัล. base URL จาก `process.env` จะไปกองที่ `unresolved_api_origins`
2. **ปานกลาง · แนะนำ.** ไม่มีเซิร์ฟเวอร์ใน repo นี้. รายการ unmapped จึงเป็นสัญญาข้าม repo. เก็บรายการ path ที่ gateway รับไว้ในเอกสารหรือ baseline จะได้ไม่ปนกับบั๊กจริง
3. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
4. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `backOffice`, `menu_click`
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
7. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 458 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

## Python

18 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `Meta/MetaTrader`

ภาษา: Python 253, HTML 58, JavaScript 36, Shell 5, XML 4, CSS 4. เวลาสแกน 596 ms. error หลัก: unmapped 1, unknown settings 0, missing DOM 7. info: unresolved routes 0, undeclared env 12, unused settings 0, เอกสารหลุด 20.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 1 จุด ทั้งที่ repo มีทั้งฝั่งเรียกและฝั่งให้บริการ. ตัวอย่าง `POST /api/restart_headless` ที่ `server/static/js/api.js:183`. ไล่ prefix ของ `@RequestMapping` / App Router ให้ตรงกับสตริงที่ไคลเอนต์เรียก
2. **ยาก · ยืนยันจาก codemap.** `missing_dom_ids` 7 ตัว เช่น `#bar-free-margin` ที่ `server/static/js/ui_dashboard.js:33`, `#hist-pf-note` ที่ `server/static/js/ui_history.js:263`, `#hist-realized-pnl` ที่ `server/static/js/ui_history.js:261`. JS หรือ HTMX อ้าง id ที่ไม่มีในเทมเพลตที่ codemap มองเห็น
3. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 20 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `bot_state.json` (path) ใน `AGENTS.md:80`; `bot_state.json` (path) ใน `AGENTS.md:84`. ตรวจไฟล์ที่ถูกสแกน 5 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
4. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `AGY_PATH`, `API_SERVER_URL`, `API_TOKEN`, `CLAUDE_PATH`, `COPILOT_ALLOWED_HOSTS`, `COPILOT_CLI_PATH`, `COPILOT_ENABLED`, `COPILOT_MAX_CONTEXT_CHARS`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
5. **ปานกลาง · แนะนำ.** Python (Python 253, HTML 58, JavaScript 36, Shell 5). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
6. **ปานกลาง · ยืนยันจาก codemap.** คีย์ใน env example ที่ไม่เจอผู้อ่าน: `DEFAULT_MAX_DAILY_LOSS`, `MT5_INVESTOR`, `MT5_NAME`, `MT5_TYPE`
7. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `activeRiskViewMode`, `currentSettingsSymbol`
8. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
9. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 596 ms
10. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`

### `MD/draco-md-repo`

ภาษา: Python 10, HTML 2. เวลาสแกน 97 ms. error หลัก: unmapped 3, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 3 จุด เช่น `GET /api/feedback` ที่ `skills/skill-creator/eval-viewer/viewer.html:666`; `POST /api/feedback` ที่ `skills/skill-creator/eval-viewer/viewer.html:1012`; `POST /api/feedback` ที่ `skills/skill-creator/eval-viewer/viewer.html:1044`
2. **ปานกลาง · แนะนำ.** Python (Python 10, HTML 2). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 97 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AI/LoopEngineer`

ภาษา: Shell 12, JavaScript 2, HTML 2, CSS 2, Python 2. เวลาสแกน 143 ms. error หลัก: unmapped 1, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 1 จุด เช่น `GET /api/browse-dirs${query}` ที่ `create-task-ui/public/app.js:283`
2. **ปานกลาง · แนะนำ.** ไฟล์มากสุดเป็น Shell (Shell 12, JavaScript 2, HTML 2, CSS 2). adapter ของ Python เน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 143 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `Meta/MetaGrid`

ภาษา: Python 222, JavaScript 26, HTML 15, CSS 7, Shell 2. เวลาสแกน 469 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 11, unused settings 0, เอกสารหลุด 20.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 20 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `get_workspace` (name) ใน `AGENTS.md:7`; `move_task` (name) ใน `AGENTS.md:9`. ตรวจไฟล์ที่ถูกสแกน 6 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `DISCORD_ADMIN_IDS`, `DISCORD_BOT_TOKEN`, `DISCORD_MT5_ROOM`, `METAGRID_ARENA_PORT`, `METAGRID_BT_NO_FAST_DB`, `METAGRID_MAIN_PORT`, `METAGRID_MAIN_URL`, `METAGRID_ROLE`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
3. **ปานกลาง · แนะนำ.** Python (Python 222, JavaScript 26, HTML 15, CSS 7). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
4. **ปานกลาง · ยืนยันจาก codemap.** คีย์ใน env example ที่ไม่เจอผู้อ่าน: `BASE_LOT`, `BASKET_BE_BUFFER_POINTS`, `BASKET_TP_USD`, `GRID_STEP_POINTS`, `LOOP_INTERVAL_SEC`, `LOT_MULTIPLIER`, `MAX_LAYERS`, `MAX_LOT_PER_ORDER`
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 469 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `Claude-BugHunter`

ภาษา: Python 88, Shell 3, YAML 2. เวลาสแกน 228 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 15.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 15 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `./recon/` (path) ใน `docs/cbh-cli.md:9`; `crt.sh` (path) ใน `docs/cbh-cli.md:123`. ตรวจไฟล์ที่ถูกสแกน 8 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · แนะนำ.** Python (Python 88, Shell 3, YAML 2). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
3. **ง่าย · แนะนำ.** มี `pyproject.toml` แต่ยังไม่เห็น `[tool.codemap]`. ใส่บล็อกนี้ได้ถ้าต้องการตั้งค่าโดยไม่เพิ่มไฟล์ใหม่
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 228 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AI/HermesAgent`

ภาษา: Python 101, TypeScript 36, Shell 7, HTML 6, YAML 2, JavaScript 2. เวลาสแกน 228 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 12, unused settings 0, เอกสารหลุด 4.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 4 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `sandbox/daily_youtube_summary.md` (path) ใน `AGENTS.md:109`; `SOUL.md` (path) ใน `docs/INSTALL_NEW_MACHINE.md:43`. ตรวจไฟล์ที่ถูกสแกน 4 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `ADMIN_PASSWORD`, `ADMIN_PORTAL_PASSWORD`, `ADMIN_PORTAL_PORT`, `BROWSER_FORCE_HEADLESS`, `DISPLAY`, `EMBEDDING_API_BASE`, `EMBEDDING_MODEL`, `HERMES_ACTIVE_CHANNEL_ID`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
3. **ปานกลาง · แนะนำ.** Python (Python 101, TypeScript 36, Shell 7, HTML 6). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 228 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `AI/HermesAgentVoid`

ภาษา: Python 68, TypeScript 14, Shell 6, HTML 2, JavaScript 2, CSS 1. เวลาสแกน 162 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 4.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 4 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `.venv/bin/python` (path) ใน `AGENTS.md:48`; `sandbox/daily_youtube_summary.md` (path) ใน `AGENTS.md:107`. ตรวจไฟล์ที่ถูกสแกน 3 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · แนะนำ.** Python (Python 68, TypeScript 14, Shell 6, HTML 2). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 162 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `AI/TerCode`

ภาษา: Python 34, YAML 9, Shell 2. เวลาสแกน 150 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 7, unused settings 0, เอกสารหลุด 3.

1. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 3 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `max_model_len` (name) ใน `docs/architecture_deep_dive.md:35`; `clearance_level` (name) ใน `docs/architecture_deep_dive.md:274`. ตรวจไฟล์ที่ถูกสแกน 1 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
2. **ปานกลาง · ยืนยันจาก codemap.** โค้ดอ่าน env ที่ไม่มีใน `.env.example`: `API_BASE_URL`, `APP_API_KEY`, `OPENROUTER_API_KEY`, `TER_INSECURE_SSL`, `TER_MODEL`, `TER_SHOW_DIFF`, `TMUX`. เพิ่มคีย์ใน example หรือเลิกอ่านชื่อที่เลิกใช้แล้ว
3. **ปานกลาง · แนะนำ.** Python (Python 34, YAML 9, Shell 2). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
4. **ปานกลาง · ยืนยันจาก codemap.** คีย์ใน env example ที่ไม่เจอผู้อ่าน: `CACHE_SIMILARITY_THRESHOLD`, `CACHE_TTL_SECONDS`, `CHUNK_PERCENTILE_THRESHOLD`, `DEFAULT_COLLECTION_NAME`, `EMBEDDING_MODEL`, `ENABLE_SEMANTIC_CACHE`, `HOST`, `LLM_MODEL`
5. **ง่าย · แนะนำ.** มี `pyproject.toml` แต่ยังไม่เห็น `[tool.codemap]`. ใส่บล็อกนี้ได้ถ้าต้องการตั้งค่าโดยไม่เพิ่มไฟล์ใหม่
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 150 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `ADMIN/acm-admin-portal-in-gw-robot`

ภาษา: Python 14, Robot Framework 10, YAML 7, HTML 2, Shell 2, XML 1. เวลาสแกน 62 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** Python (Python 14, Robot Framework 10, YAML 7, HTML 2). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
3. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 62 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `AI/CoWork`

ภาษา: Python 10, HTML 1. เวลาสแกน 56 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** Python (Python 10, HTML 1). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
2. **ง่าย · แนะนำ.** มี `pyproject.toml` แต่ยังไม่เห็น `[tool.codemap]`. ใส่บล็อกนี้ได้ถ้าต้องการตั้งค่าโดยไม่เพิ่มไฟล์ใหม่
3. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 56 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `AI/Stat`

ภาษา: Python 18, HTML 10, Shell 4, CSS 2, JavaScript 1. เวลาสแกน 162 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** Python (Python 18, HTML 10, Shell 4, CSS 2). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 162 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `AI/StatPerf`

ภาษา: Python 5, Shell 4, HTML 1, CSS 1, JavaScript 1. เวลาสแกน 86 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** Python (Python 5, Shell 4, HTML 1, CSS 1). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 86 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MERCHANT/acm-backoffice-core-ui-eks-robot`

ภาษา: Python 20, Robot Framework 6, YAML 3, HTML 2, Shell 2, XML 1. เวลาสแกน 62 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** Python (Python 20, Robot Framework 6, YAML 3, HTML 2). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
3. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 62 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MERCHANT/acm-backoffice-core-ui-robot`

ภาษา: Python 20, Robot Framework 4, YAML 4, Shell 3. เวลาสแกน 84 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** Python (Python 20, Robot Framework 4, YAML 4, Shell 3). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
3. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 84 ms
8. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
9. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
10. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน

### `MiniDeck`

ภาษา: Python 1, HTML 1, Shell 1. เวลาสแกน 56 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** Python (Python 1, HTML 1, Shell 1). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 56 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `PERF/acm-draco-performance-script`

ภาษา: Shell 8, Python 2. เวลาสแกน 79 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ไฟล์มากสุดเป็น Shell (Shell 8, Python 2). adapter ของ Python เน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 79 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `TEST/acm-robotframework-orionumarketadmlibrary`

ภาษา: Python 15, HTML 1, YAML 1, Robot Framework 1. เวลาสแกน 413 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** Python (Python 15, HTML 1, YAML 1, Robot Framework 1). adapter ปัจจุบันเน้น FastAPI และ Flask. Django, script ล้วน, หรือ Robot ที่เรียกผ่าน library จะไม่ขึ้นเป็น route
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 413 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `codemap-lint`

ภาษา: Python 53. เวลาสแกน 115 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** repo นี้คือตัว codemap เอง (Python 53). `--check` เงียบเพราะไม่มีสัญญา route ให้ตรวจ ใช้ผลจากโปรเจกต์อื่นในรายงานนี้เป็นตัววัด
2. **ง่าย · แนะนำ.** ไม่เจอ `.env.example`. ถ้าแอปอ่าน env ให้เพิ่มไฟล์ตัวอย่างเพื่อให้ `undeclared_env_reads` ทำงาน
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 115 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `codemap-lint` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

## Swift

2 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `AI/TravelPlus`

ภาษา: XML 7, Swift 5, Kotlin 4, YAML 3, Shell 1, Python 1. เวลาสแกน 101 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 4.

1. **ยาก · ช่องว่างของเครื่องมือ.** codemap 0.1.0 ไม่มี adapter สำหรับ Swift (XML 7, Swift 5, Kotlin 4, YAML 3). ผล `--check` ที่ว่างแปลว่าเครื่องมือไม่ได้ตรวจสัญญาของภาษานี้
2. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 4 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `NavigationBar` (name) ใน `AGENTS.md:324`; `ListenableBuilder` (name) ใน `AGENTS.md:369`. ตรวจไฟล์ที่ถูกสแกน 1 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 101 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `AI/TravelPlus` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `AI/ClashRoyal`

ภาษา: Swift 11, XML 7, Kotlin 4, YAML 2, Shell 2, HTML 1. เวลาสแกน 93 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** codemap 0.1.0 ไม่มี adapter สำหรับ Swift (Swift 11, XML 7, Kotlin 4, YAML 2). ผล `--check` ที่ว่างแปลว่าเครื่องมือไม่ได้ตรวจสัญญาของภาษานี้
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 93 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `AI/ClashRoyal` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

## Groovy

4 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `ETL/acm-dp-aws-generic-etl-config`

ภาษา: YAML 27, Groovy 16, Python 2, Shell 2. เวลาสแกน 2039 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 10, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** จัดอยู่ในกลุ่ม Groovy แม้ไฟล์มากสุดจะเป็น YAML (YAML 27, Groovy 16, Python 2, Shell 2). codemap 0.1.0 ไม่มี parser ของ Groovy.  `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 10 คีย์ เช่น `application.monitor.timeout_second`, `gcsKey.bucket`, `gcsKey.location`, `gcsRetry.max_backoff_time_second`, `gcsRetry.max_retry_count`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 2039 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `AVB/avb-groovy-script`

ภาษา: Groovy 1093. เวลาสแกน 196 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Groovy (Groovy 1093) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 196 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `AVB/avb-groovy-script` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `PERF/acm-job-eks`

ภาษา: Groovy 151, Shell 1. เวลาสแกน 57 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Groovy (Groovy 151, Shell 1) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** ชื่อลงท้าย `-eks` มักเป็นคู่ของ repo เดิม. เทียบสัญญา route/env กับตัวที่ไม่ติด `-eks` หลังย้ายคลัสเตอร์
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 57 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `TEST/acm-robot-daily`

ภาษา: Groovy 2955, YAML 327, Shell 16, JavaScript 3. เวลาสแกน 240 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Groovy (Groovy 2955, YAML 327, Shell 16, JavaScript 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 240 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `TEST/acm-robot-daily` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

## Robot Framework

31 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `MERCHANT/acm-merchant-notification-platform-robot`

ภาษา: Robot Framework 45, XML 10, HTML 8, YAML 7, Python 7, Shell 4. เวลาสแกน 1011 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 2. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `missing_dom_ids` 2 ตัว เช่น `#debug` ที่ `log_00172.html:960`, `#theme-toggle` ที่ `log_00172.html:1864`. JS หรือ HTMX อ้าง id ที่ไม่มีในเทมเพลตที่ codemap มองเห็น
2. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 45, XML 10, HTML 8, YAML 7) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
3. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 1011 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-merchant-backoffice-composite`

ภาษา: Robot Framework 162, Java 98, YAML 75, HTML 47, Python 24, XML 22. เวลาสแกน 709 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 1. info: unresolved routes 0, undeclared env 0, unused settings 17, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `missing_dom_ids` 1 ตัว เช่น `#debug` ที่ `acm-merchant-backoffice-ui-robot/output/archive_fail_20_cases_20260528/report_rerun_20_cases.html:587`. JS หรือ HTMX อ้าง id ที่ไม่มีในเทมเพลตที่ codemap มองเห็น
2. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 162, Java 98, YAML 75, HTML 47) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 17 คีย์ เช่น `application.merchantAPI.context-path`, `application.merchantAPI.domain`, `application.merchantOperatorAPI.context-path`, `application.merchantOperatorAPI.domain`, `application.swaggerConfiguration.apiVersion`. อาจเป็นคีย์ที่ไม่มีฟิลด์ `@ConfigurationProperties` ให้จับในไฟล์ที่ตัวตรวจเดิน หรือเป็นคีย์ที่ไม่มีผู้อ่านแล้ว
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 709 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-merchant-backoffice-ui-robot`

ภาษา: Robot Framework 182, HTML 97, YAML 58, XML 44, Python 24, Shell 11. เวลาสแกน 149 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 37.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 182, HTML 97, YAML 58, XML 44) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 37 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `authorization_profile/` (path) ใน `AGENTS.md:46`; `b2b_scope/` (path) ใน `AGENTS.md:46`. ตรวจไฟล์ที่ถูกสแกน 3 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
3. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 149 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `QR/acm-merchant-qr-service-robot`

ภาษา: Robot Framework 17, YAML 13, HTML 4, Python 3, XML 2, Shell 2. เวลาสแกน 58 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 20.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 17, YAML 13, HTML 4, Python 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ยาก · ยืนยันจาก codemap.** `--check-docs` ไม่เจอ 20 token ในโค้ดที่ถูก backtick ในเอกสาร. ตัวอย่าง `RequestsLibrary` (name) ใน `AGENTS.md:99`; `OperatingSystem` (name) ใน `AGENTS.md:99`. ตรวจไฟล์ที่ถูกสแกน 2 ไฟล์. บางรายการเป็นคำอธิบายในเอกสารทดสอบ จึงควรใส่ ignore ใน `.codemap.toml` เฉพาะ token ที่ตั้งใจไม่ให้มีในซอร์ส
3. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 58 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `AVB/acm-draco-utility-job-robot`

ภาษา: Shell 18, Robot Framework 17, YAML 4, Python 3. เวลาสแกน 76 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** จัดอยู่ในกลุ่ม Robot Framework แม้ไฟล์มากสุดจะเป็น Shell (Shell 18, Robot Framework 17, YAML 4, Python 3). codemap 0.1.0 ไม่มี parser ของ Robot Framework.  `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 76 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `AVB/acm-sakaar-utility-job-robot`

ภาษา: Robot Framework 20, Shell 16, YAML 6, Python 3. เวลาสแกน 67 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 20, Shell 16, YAML 6, Python 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 67 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `AVB/avb-moneyplus-service-robot`

ภาษา: YAML 54, Robot Framework 39, Python 6, Shell 4, HTML 2, XML 1. เวลาสแกน 99 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** จัดอยู่ในกลุ่ม Robot Framework แม้ไฟล์มากสุดจะเป็น YAML (YAML 54, Robot Framework 39, Python 6, Shell 4). codemap 0.1.0 ไม่มี parser ของ Robot Framework.  `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 99 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `AVB/avb-retail-deposit-composite-robot`

ภาษา: Robot Framework 239, YAML 130, Python 7, HTML 2, Shell 2, XML 1. เวลาสแกน 127 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 239, YAML 130, Python 7, HTML 2) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 127 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `BIZ/acm-biz-connect-helper-robot`

ภาษา: Robot Framework 11, YAML 7, Python 5, Shell 3, HTML 2, XML 1. เวลาสแกน 71 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 11, YAML 7, Python 5, Shell 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 71 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `BIZ/acm-biz-connect-idp-composite-robot`

ภาษา: Robot Framework 42, YAML 19, Python 7, Shell 3, HTML 2, XML 1. เวลาสแกน 73 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 42, YAML 19, Python 7, Shell 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 73 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `BIZ/acm-biz-connect-profile-robot`

ภาษา: Robot Framework 121, YAML 62, Python 6, Shell 3, HTML 2, XML 1. เวลาสแกน 108 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 121, YAML 62, Python 6, Shell 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 108 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `BIZ/acm-merchant-pt-composite-robot`

ภาษา: Robot Framework 45, YAML 17, Python 4, HTML 2, Shell 2, XML 1. เวลาสแกน 67 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 45, YAML 17, Python 4, HTML 2) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 67 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `GAME/acm-game-api-gateway-robot`

ภาษา: Robot Framework 5, YAML 3, Shell 2. เวลาสแกน 48 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 5, YAML 3, Shell 2) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 48 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `GAME/acm-game-center-cms-robot`

ภาษา: Robot Framework 30, YAML 17, Python 7, HTML 2, Shell 2, XML 1. เวลาสแกน 65 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 30, YAML 17, Python 7, HTML 2) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 65 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MERCHANT/acm-backoffice-in-gateway-robot`

ภาษา: Robot Framework 15, HTML 8, YAML 6, XML 5, Shell 4. เวลาสแกน 68 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 15, HTML 8, YAML 6, XML 5) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 68 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MERCHANT/acm-merchant-api-robot`

ภาษา: Robot Framework 178, YAML 38, Python 3. เวลาสแกน 86 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 178, YAML 38, Python 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 86 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MERCHANT/acm-merchant-api-robot-py3`

ภาษา: Robot Framework 297, YAML 79, Python 9, Shell 6, HTML 3, XML 1. เวลาสแกน 133 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 297, YAML 79, Python 9, Shell 6) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 133 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `MERCHANT/acm-merchant-api-robot-py3` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `MERCHANT/acm-merchant-daemon-robot`

ภาษา: Robot Framework 52, YAML 22, Python 3, HTML 2, Shell 2, XML 1. เวลาสแกน 62 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 52, YAML 22, Python 3, HTML 2) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 62 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MERCHANT/acm-merchant-notification-creator-robot`

ภาษา: Robot Framework 34, YAML 10, Python 5, XML 2, HTML 2, Shell 2. เวลาสแกน 70 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 34, YAML 10, Python 5, XML 2) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 70 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MERCHANT/acm-p2p-noti-creator-service-robot`

ภาษา: Robot Framework 17, YAML 6, Python 5, Shell 3. เวลาสแกน 60 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 17, YAML 6, Python 5, Shell 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 60 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MERCHANT/kym-file-operator-service-robot`

ภาษา: Robot Framework 15, YAML 7, Shell 3, HTML 2, Python 2, XML 1. เวลาสแกน 53 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 15, YAML 7, Shell 3, HTML 2) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 53 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MYPOLICY/acm-my-policy-mini-app-robot`

ภาษา: Robot Framework 24, XML 6, HTML 6, Python 6, YAML 3, Shell 2. เวลาสแกน 146 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 24, XML 6, HTML 6, Python 6) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชั้นแสดงผล. เก็บ path ที่เรียกไว้ให้ตรงกับ gateway และรัน `--check` ซ้ำหลังย้าย prefix
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 146 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MYPOLICY/insure-miniapp-gateway-robot`

ภาษา: Robot Framework 20, YAML 8, Shell 3, Python 3. เวลาสแกน 67 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 20, YAML 8, Shell 3, Python 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 67 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `MYPOLICY/insure-policy-composite-robot`

ภาษา: Robot Framework 17, YAML 16, Shell 5, Python 3, HTML 2, XML 1. เวลาสแกน 72 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 17, YAML 16, Shell 5, Python 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 72 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `Partner/partner-reg-backoffice-ui-robot`

ภาษา: Robot Framework 43, Python 23, YAML 18, Shell 3, HTML 2, XML 1. เวลาสแกน 87 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 43, Python 23, YAML 18, Shell 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 87 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `Saving/acm-saving-service-api-robot`

ภาษา: Robot Framework 128, YAML 46, Python 9, XML 6, HTML 2, Shell 2. เวลาสแกน 84 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 128, YAML 46, Python 9, XML 6) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 84 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `Saving/acm-saving-trans-service-robot`

ภาษา: Robot Framework 8, Python 7, YAML 4, HTML 2, Shell 2, XML 1. เวลาสแกน 54 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 8, Python 7, YAML 4, HTML 2) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 54 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `TEST/acm-merchant-api-robot-py3`

ภาษา: Robot Framework 295, YAML 79, Python 7, Shell 6, HTML 2, XML 1. เวลาสแกน 99 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 295, YAML 79, Python 7, Shell 6) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 99 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `TEST/acm-merchant-api-robot-py3` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `TEST/acm-merchant-backoffice-ui-robot`

ภาษา: Robot Framework 168, YAML 49, Python 41, HTML 18, Shell 11, XML 1. เวลาสแกน 112 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 168, YAML 49, Python 41, HTML 18) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 112 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `TEST/acm-merchant-portal-ui-robot`

ภาษา: Robot Framework 14, Python 4, YAML 3. เวลาสแกน 51 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 14, Python 4, YAML 3) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 51 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `acm-draco-utility-job-robot`

ภาษา: Robot Framework 20, Shell 16, YAML 6, HTML 4, Python 3, XML 2. เวลาสแกน 85 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Robot Framework (Robot Framework 20, Shell 16, YAML 6, HTML 4) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 85 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

## Gherkin

7 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `AVB/avb-fp-retaildp-karate`

ภาษา: Gherkin 102, JavaScript 16, Shell 3, YAML 1, XML 1. เวลาสแกน 145 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Gherkin (Gherkin 102, JavaScript 16, Shell 3, YAML 1) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 145 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `KARATE/acm-tmn-karate-mock-template`

ภาษา: Gherkin 751, Shell 129, XML 29, JavaScript 5, YAML 1, Python 1. เวลาสแกน 284 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Gherkin (Gherkin 751, Shell 129, XML 29, JavaScript 5) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 284 ms
6. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
7. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
8. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
9. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
10. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI

### `KARATE/tmn-insurance-karate`

ภาษา: Gherkin 22, JavaScript 2, Shell 2, XML 1, YAML 1. เวลาสแกน 76 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Gherkin (Gherkin 22, JavaScript 2, Shell 2, XML 1) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 76 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/tmn-merchant-karate`

ภาษา: Gherkin 37, Shell 3, JavaScript 2, XML 1, YAML 1. เวลาสแกน 68 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Gherkin (Gherkin 37, Shell 3, JavaScript 2, XML 1) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 68 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MYPOLICY/tmn-aaa-karate`

ภาษา: Gherkin 17, Shell 4, JavaScript 2, XML 1, YAML 1. เวลาสแกน 64 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Gherkin (Gherkin 17, Shell 4, JavaScript 2, XML 1) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 64 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MYPOLICY/tmn-insurance-karate`

ภาษา: Gherkin 22, XML 2, JavaScript 2, Shell 2, YAML 1, Java 1. เวลาสแกน 82 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Gherkin (Gherkin 22, XML 2, JavaScript 2, Shell 2) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 82 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `Partner/tmn-partner-karate`

ภาษา: Gherkin 31, JavaScript 5, Shell 2, XML 1, YAML 1. เวลาสแกน 69 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** ภาษาหลักคือ Gherkin (Gherkin 31, JavaScript 5, Shell 2, XML 1) ซึ่ง codemap 0.1.0 ไม่มี parser. `--check` จึงไม่พิสูจน์ว่า keyword หรือ feature ยังยิง path เดิม. ใช้ `--find <path>` ค้นข้อความ หรือแยกสัญญา API ไว้ในไฟล์ที่เครื่องมืออ่านได้
2. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
3. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
4. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
5. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 69 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

## Shell

3 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `GAME/acm-tmn-th-game-center-mock`

ภาษา: Shell 2. เวลาสแกน 138 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ไฟล์ส่วนใหญ่เป็น Shell (Shell 2). codemap อ่าน env ในสคริปต์ได้บางส่วน แต่ไม่เข้าใจ control flow
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 138 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `GAME/acm-tmn-th-game-center-mock` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `OAG/acm-tmn-th-eks-oag-mock`

ภาษา: Shell 3. เวลาสแกน 97 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ไฟล์ส่วนใหญ่เป็น Shell (Shell 3). codemap อ่าน env ในสคริปต์ได้บางส่วน แต่ไม่เข้าใจ control flow
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 97 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `OAG/acm-tmn-th-eks-oag-mock` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `PERF/acm-vulcan-performance-script`

ภาษา: Shell 7. เวลาสแกน 63 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ไฟล์ส่วนใหญ่เป็น Shell (Shell 7). codemap อ่าน env ในสคริปต์ได้บางส่วน แต่ไม่เข้าใจ control flow
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 63 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `PERF/acm-vulcan-performance-script` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

## Config

3 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `CONFIG/acm-tmn-eks-app-configs`

ภาษา: Shell 2880, YAML 2032, XML 142, JavaScript 117, PHP 24, HTML 6. เวลาสแกน 4495 ms. error หลัก: unmapped 13, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 16469, เอกสารหลุด 0.

1. **ยาก · ยืนยันจาก codemap.** `unmapped_fetches` 13 จุด และต้นไม้นี้ไม่มี route ฝั่งเซิร์ฟเวอร์ (Java/Kotlin/Go/Python น้อยกว่าเกณฑ์). ตัวอย่าง `/api/v1/` ที่ `dev/coupon-admin-micro-ui/application.config.js:7`; `/api/v1/` ที่ `dev/customer-tag-micro-ui/application.config.js:9`; `/api/` ที่ `dev/ussd-report-service/application.config.js:9`. สัญญาอยู่ที่ gateway หรือ service อื่น ควรบันทึก prefix และชื่อ repo คู่ไว้ให้ `--check` แยกได้
2. **ยาก · ช่องว่างของเครื่องมือ.** repo นี้เป็นคลังคอนฟิก (Shell 2880, YAML 2032, XML 142, JavaScript 117). การรัน `--check` ที่ root ทำให้คีย์ YAML ทั้งองค์กรกลายเป็น `unused_settings`. สแกนทีละบริการแทน
3. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 16469 คีย์ เช่น `3ds.mcc-blacklist`, `3ds.product-code`, `3ds.return-uri`, `BACKUP_STORAGE_BUCKET`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
4. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `ENVIRONMENT`, `alipayConfig`, `appEnv`, `clientConfig`, `externalLink`, `financialConfig`
5. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
6. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
7. **ง่าย · แนะนำ.** มีไฟล์ env และรอบนี้ไม่พบคีย์อ่านแล้วไม่ประกาศ. คง `.env.example` ให้ครบทุกชื่อที่โปรเซสอ่าน โดยไม่ใส่ค่าลับ
8. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 4495 ms
9. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
10. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน

### `CONFIG/acm-docker-ecs-app-configs`

ภาษา: YAML 506, Shell 505, XML 102, PHP 12, Python 11, JavaScript 10. เวลาสแกน 1353 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 7176, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** repo นี้เป็นคลังคอนฟิก (YAML 506, Shell 505, XML 102, PHP 12). การรัน `--check` ที่ root ทำให้คีย์ YAML ทั้งองค์กรกลายเป็น `unused_settings`. สแกนทีละบริการแทน
2. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 7176 คีย์ เช่น `3rdparty.client.id`, `3rdparty.client.secret`, `3rdparty.redirect.uri`, `BACKUP_STORAGE_BUCKET`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
3. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `config`, `externalLink`, `irsAdminSettings`
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 1353 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `AVB/avb-eks-app-configs`

ภาษา: YAML 720, Shell 700, XML 44, JavaScript 24. เวลาสแกน 1109 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 3631, เอกสารหลุด 0.

1. **ยาก · ช่องว่างของเครื่องมือ.** repo นี้เป็นคลังคอนฟิก (YAML 720, Shell 700, XML 44, JavaScript 24). การรัน `--check` ที่ root ทำให้คีย์ YAML ทั้งองค์กรกลายเป็น `unused_settings`. สแกนทีละบริการแทน
2. **ปานกลาง · ยืนยันจาก codemap.** `unused_settings` 3631 คีย์ เช่น `account-types.CHECKING.en`, `account-types.CHECKING.th`, `account-types.SAVING.en`, `account-types.SAVING.th`. ปริมาณนี้สูงเกินกว่าจะไล่ทีละคีย์. ถ้าเป็นคลัง config ทั้งองค์กร ให้รัน codemap ทีละบริการด้วย `--root` เพราะตัวตรวจกำลังถือว่าทุกคีย์ใน YAML คือสัญญาของแอปเดียว
3. **ง่าย · ยืนยันจาก codemap.** `window` handler ที่ประกาศแล้วไม่ถูกเรียก: `ENVIRONMENT`, `env`
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 1109 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

## Unknown

7 โปรเจกต์. ข้อ 1 ของแต่ละรายการคือเรื่องที่กระทบสัญญามากสุดใน repo นั้น

### `ADMIN/acm-admin-portal-layout`

ภาษา: ไม่มีไฟล์ที่จำภาษาได้. เวลาสแกน 44 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** เดินไฟล์แล้วไม่เจอภาษาที่ codemap รองรับเป็นหลัก (ไม่พบซอร์สที่นับได้)
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 44 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `ADMIN/acm-admin-portal-layout` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `AI/acmdlc-agents`

ภาษา: ไม่มีไฟล์ที่จำภาษาได้. เวลาสแกน 51 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** เดินไฟล์แล้วไม่เจอภาษาที่ codemap รองรับเป็นหลัก (ไม่พบซอร์สที่นับได้)
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 51 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `AI/acmdlc-agents` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `AppleApp/TabTab`

ภาษา: ไม่มีไฟล์ที่จำภาษาได้. เวลาสแกน 174 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** เดินไฟล์แล้วไม่เจอภาษาที่ codemap รองรับเป็นหลัก (ไม่พบซอร์สที่นับได้)
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 174 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `AppleApp/TabTab` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `LLMWIKI`

ภาษา: ไม่มีไฟล์ที่จำภาษาได้. เวลาสแกน 52 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** เดินไฟล์แล้วไม่เจอภาษาที่ codemap รองรับเป็นหลัก (ไม่พบซอร์สที่นับได้)
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** เอกสารที่ตรวจมี 2 ไฟล์ และ `--check-docs` ไม่พบ token หลุด. คงบล็อกคำสั่ง codemap ไว้ในเอกสารนั้นเมื่อมีคนแก้สัญญา API
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 52 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `LLMWIKI` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `MERCHANT/acm-backoffice-in-gateway-eks-robot`

ภาษา: ไม่มีไฟล์ที่จำภาษาได้. เวลาสแกน 53 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** เดินไฟล์แล้วไม่เจอภาษาที่ codemap รองรับเป็นหลัก (ไม่พบซอร์สที่นับได้)
3. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 53 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

### `MERCHANT/acm-merchant-platform-detail-design`

ภาษา: ไม่มีไฟล์ที่จำภาษาได้. เวลาสแกน 53 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** เดินไฟล์แล้วไม่เจอภาษาที่ codemap รองรับเป็นหลัก (ไม่พบซอร์สที่นับได้)
2. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
3. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
4. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 53 ms
5. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
6. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
7. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
8. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`
9. **ง่าย · แนะนำ.** เก็บตัวอย่างคำสั่งที่ทีมใช้จริงไว้ใน README สั้น ๆ เช่น `codemap --outline` ไฟล์ทางเข้า และ `codemap --check -q` ใน CI
10. **ง่าย · แนะนำ.** รอบหน้าให้รันจาก `MERCHANT/acm-merchant-platform-detail-design` โดยตรง ด้วย `codemap --check --json` แล้วตามด้วย `codemap --check-docs` จะได้ไม่ไปเดิน repo อื่นในโฟลเดอร์แม่

### `TEST/acm-backoffice-core-ui-playwright`

ภาษา: ไม่มีไฟล์ที่จำภาษาได้. เวลาสแกน 48 ms. error หลัก: unmapped 0, unknown settings 0, missing DOM 0. info: unresolved routes 0, undeclared env 0, unused settings 0, เอกสารหลุด 0.

1. **ปานกลาง · แนะนำ.** ชื่อ repo เป็นชุดทดสอบ. อย่าใช้ exit code ของ `--check` เป็นเกณฑ์คุณภาพของโปรดักต์โดยยังไม่แยก URL ของ keyword ทดสอบออกจากสัญญาแอป
2. **ปานกลาง · แนะนำ.** เดินไฟล์แล้วไม่เจอภาษาที่ codemap รองรับเป็นหลัก (ไม่พบซอร์สที่นับได้)
3. **ปานกลาง · แนะนำ.** คู่โปรดักต์อยู่คนละโฟลเดอร์. เวลา endpoint เปลี่ยน ต้องแก้ทั้ง service และชุดทดสอบ แล้วใช้ `--find` ชื่อ path เดิมเพื่อไล่ที่ตกหล่น
4. **ง่าย · แนะนำ.** ยังไม่มี `.codemap.toml`. เพิ่มเมื่อต้องการ baseline, ignore token ในเอกสาร, หรือกรอบหลายบริการ แล้วค่อยเปิด `--check` ใน CI
5. **ง่าย · แนะนำ.** ยังไม่พบ `AGENTS.md` หรือ `CLAUDE.md`. ใส่คำสั่ง `codemap --outline` ก่อนอ่านไฟล์ยาว, `--find` ตาม path, และ `--check` หลังแก้ route จะช่วยให้เอเจนต์ไม่แก้ชั้นเดียว
6. **ง่าย · แนะนำ.** ใช้ `codemap --outline <ไฟล์หลัก>` ก่อนเปิดไฟล์ยาว และ `codemap --find <path>` เมื่อจะเปลี่ยน endpoint. รอบนี้ใช้เวลาสแกน 48 ms
7. **ง่าย · แนะนำ.** ต่อท้ายงานแก้ route, fetch, HTMX, id ใน DOM, หรือคีย์ env ด้วย `codemap --check` และหลังเปลี่ยนชื่อสัญลักษณ์ในเอกสารด้วย `codemap --check-docs`
8. **ง่าย · แนะนำ.** เปิด `--json` เมื่อให้เอเจนต์อ่านผล จะได้ตัดหมวดที่ว่างออกและประหยัดโทเคน
9. **ง่าย · แนะนำ.** หลังย้าย path ให้ค้นของเก่าด้วย `codemap --find <path เดิม> --exact` ใน repo นี้และ repo คู่กัน
10. **ง่าย · แนะนำ.** ถ้าผล info กว้างเพราะไฟล์สร้างอัตโนมัติ ให้ใส่โฟลเดอร์นั้นใน exclude ของ `.codemap.toml`

## วิธีอ่านผลรอบหน้า

รันจากรากของ repo เดียว ไม่ใช่จาก `~/Projects`. ใช้ `codemap --check --json` สำหรับสัญญาข้ามชั้น และ `codemap --check-docs` หลังแก้เอกสาร. ถ้าเป็นหน้าบ้านที่เรียกบริการอื่น ให้มี baseline ของ path ที่รู้ว่าอยู่คนละ repo ก่อนเปิดเกณฑ์นี้ใน CI
