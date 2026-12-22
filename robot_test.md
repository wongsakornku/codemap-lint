# ทดสอบ codemap-lint กับโปรเจกต์ Robot ใน MERCHANT

วัดซ้ำอีกครั้งวันที่ 2026-12-22 บนซอร์สปัจจุบัน หลังแก้การค้นหา keyword ใน BuiltIn wrapper ที่ซ้อนกันและเปลี่ยนวิธีใช้ลิมิตผลค้นหา ชุดวัดใช้คำถามเดิม 15 ข้อจากห้าโปรเจกต์ แล้วเพิ่ม 3 ข้อจาก `acm-merchant-api-robot-py3` ตำแหน่งเรียกและจำนวนโทเคนเท่ากับรอบก่อนหน้า ส่วนเวลาเป็นของรอบนี้

## ผลรวม

ทุกเครื่องมือเจอนิยาม **18/18** บนคำถามชื่อเต็ม จำนวนจุดเรียกอ้างอิงทั้งหมดคือ 370 ตำแหน่งในซอร์ส

| เครื่องมือ | เวลา warm (มัธยฐาน / เฉลี่ย) | โทเคนประมาณ | ตำแหน่งเรียกที่เจอ |
| --- | ---: | ---: | ---: |
| codemap (ลิมิต 40) | 98 ms / 178 ms | 7,409 | 199/370 |
| codemap --all | 94 ms / 174 ms | 13,726 | 370/370 |
| rg | 15 ms / 23 ms | 7,136 | 194/370 |
| grep | 7 ms / 17 ms | 7,136 | 194/370 |
| rg -i | 13 ms / 23 ms | 12,815 | 370/370 |

เมื่อเทียบเฉพาะคำถามเดิม 15 ข้อ `codemap --all` เจอ **209/209** ตำแหน่งตามตัวอ่านอ้างอิง และค่าเริ่มต้นเจอ **120/209** ตำแหน่ง

- `Common - close mapi connection` ใน `acm-merchant-api-robot` เจอ **121/121** เมื่อใช้ `--all` รวมสามจุดที่เป็น `Run Keywords` ซ้อนกันใน teardown และต่อด้วย `... AND` สองจุดอยู่ใน `create_merchant_relation.robot` บรรทัด 280 และ 307 อีกจุดอยู่ใน `create_update_merchant_relation_v3.robot` บรรทัด 77 ตรวจพฤติกรรมการเรียกชั้นในด้วย suite จำลองบน Robot Framework 6.0.2
- `Close Connection For MySQL DB` มี **48 ตำแหน่ง** รอบนี้ตัวอ่านอ้างอิงยืนยัน 48 ตำแหน่งเหมือนรอบก่อน ลิมิต 40 คืน 40 ตำแหน่งและแจ้งว่าตัดไปอีก 8 ตำแหน่ง
- ตัวค้นข้อความเจอ setup/teardown ระดับไฟล์ที่ไม่มีเทสใช้แล้ว 5 บรรทัด ใน `test_pregen_qr.robot` (บรรทัด 8 และ 11), `cancel.robot` (บรรทัด 11 และ 15) และ teardown ของ `refund.robot` (บรรทัด 15) จุดเรียกที่ยังมีผลครบ 48 บรรทัด ส่วน `Wait And Focus To Element` มีผลค้นข้อความเพิ่มจาก `[Documentation]`
- ในชุดนี้ `rg -i` ครอบคลุมตำแหน่งเรียกครบและยังพิมพ์ข้อความที่ตรงในคอมเมนต์ อาร์กิวเมนต์ หรือชื่อเทสได้ ขณะที่ Codemap จัดผลเป็นนิยามและจุดเรียกพร้อมบริบท ตัวอย่าง `SAVE MERCHANT EDD - Verify Payload Value and Excel Cell` เจอ 16/16 ทั้งคู่ Codemap ใช้ประมาณ 107 โทเคน ส่วน `rg` ใช้ 947 เพราะพิมพ์ทั้งบรรทัด

## วิธีวัด

ใช้ชื่อเต็มจากชุดเดิมที่สุ่มด้วย seed `20261222` และเลือกชุด `acm-merchant-api-robot-py3` เพิ่มโดยตรง ตารางด้านล่างใช้ชื่อจริงที่ส่งให้ทุกเครื่องมือ

ใช้รายการไฟล์ `.robot` และ `.resource` จาก discovery ของ Codemap ชุดเดียวกันสำหรับตัวอ่านอ้างอิงและตัวค้นข้อความ จึงไม่นับ `log.html`, `report.html`, `output.xml` และไฟล์ใน `results/` ที่ถูก ignore คำสั่งตัวค้นข้อความรันจากรากของโปรเจกต์ โดย `source_files` เป็น array ของพาธสัมพัทธ์ที่ผ่าน discovery แล้ว

```bash
PYTHONPATH=src python3 -m code_map --root "$project" --find "$name" --exact --kind definition --kind caller
PYTHONPATH=src python3 -m code_map --root "$project" --find "$name" --exact --kind definition --kind caller --all
rg -nH -F --no-heading -- "$name" "${source_files[@]}"
rg -nHi -F --no-heading -- "$name" "${source_files[@]}"
/usr/bin/grep -nH -F -I -- "$name" "${source_files[@]}"
```

ใช้ Robot Framework 6.0.2 อ่าน AST แบบ static เพื่อนับนิยามและตำแหน่งเรียก อ้างอิงการสืบทอดหรือทับ setup/teardown, template, ชื่อแบบ BDD และ BuiltIn wrapper ที่ซ้อนกัน ตำแหน่งเรียกนับตามคู่ไฟล์กับบรรทัดเริ่มคำสั่ง สำหรับ `rg` และ `grep` นับว่าพบถ้าผลตรงบรรทัดเริ่มคำสั่งหรือบรรทัดต่อที่มีชื่อ keyword เช่น `EWC Database Connect` ใน `... AND` ของ Suite Setup ส่วนสถิติตาม owner ใช้ตรวจการสืบทอด hook แยกจากตารางผลค้นหา

Codemap รันจาก checkout บน Python 3.15.3 และใช้ ripgrep 15.0.0 จากไบนารี Copilot บนเครื่องนี้ (`rg` ไม่อยู่บน `PATH`) เวลาต่อคำถามคือมัธยฐานจาก 3 รอบหลัง warmup 1 รอบ รวมเวลาเปิดโปรเซสและใช้แคชดิสก์ที่อุ่นแล้ว จำนวนโทเคนประมาณจาก `ceil(จำนวนไบต์ stdout / 4)` เวลาวัดจากเอาต์พุต text และตรวจตำแหน่งของ Codemap จากการรัน `--json` แยก รอบนี้ `codemap --all` ไม่พลาดช่วงคำสั่งใดใน 370 ช่วง รวม teardown ที่ `create_merchant_relation.robot` บรรทัด 280 และ 307 และ `create_update_merchant_relation_v3.robot` บรรทัด 77

## เวลาเฉลี่ยรายโปรเจกต์

| โปรเจกต์ | ไฟล์ .robot | codemap | codemap --all | rg | grep | rg -i |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| acm-merchant-notification-creator-robot | 34 | 101 ms | 99 ms | 14 ms | 7 ms | 12 ms |
| acm-merchant-api-robot | 178 | 248 ms | 246 ms | 34 ms | 31 ms | 36 ms |
| acm-backoffice-core-ui-robot | 4 | 83 ms | 81 ms | 11 ms | 5 ms | 11 ms |
| acm-p2p-noti-creator-service-robot | 17 | 89 ms | 89 ms | 14 ms | 6 ms | 14 ms |
| kym-file-operator-service-robot | 15 | 87 ms | 86 ms | 14 ms | 6 ms | 12 ms |
| acm-merchant-api-robot-py3 | 297 | 460 ms | 444 ms | 51 ms | 49 ms | 54 ms |

## ตำแหน่งเรียกรายคำถาม

แต่ละชื่อมีนิยาม 1 จุดในชุดที่วัด และคำถามที่เป็นชื่อเทสมีตำแหน่งเรียก 0 จุด

### acm-merchant-notification-creator-robot

| ชื่อที่ค้น | อ้างอิง | codemap | codemap --all | rg / grep | rg -i |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Set Expect For Verify` | 2 | 2 | 2 | 2 | 2 |
| `Close Connection For MySQL DB` | 48 | 40 | 48 | 48 | 48 |
| `TC_MNC_00027 Success - check idempotent in charge message` | 0 | 0 | 0 | 0 | 0 |

### acm-merchant-api-robot

| ชื่อที่ค้น | อ้างอิง | codemap | codemap --all | rg / grep | rg -i |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Create a contract V4 with condition` | 2 | 2 | 2 | 2 | 2 |
| `Common - close mapi connection` | 121 | 40 | 121 | 32 | 121 |
| `M01 SSuccess - Update mechant relateion with assign merchant relation type Acquirer and chancge Merchant (Acquirer1) to Merchant (Acquirer2)` | 0 | 0 | 0 | 0 | 0 |

### acm-backoffice-core-ui-robot

| ชื่อที่ค้น | อ้างอิง | codemap | codemap --all | rg / grep | rg -i |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Click main navigation in each main menu` | 1 | 1 | 1 | 1 | 1 |
| `Wait And Focus To Element` | 3 | 3 | 3 | 3 | 3 |
| `TC_BCUI_00001 Verify active sidebar menu and submenu` | 0 | 0 | 0 | 0 | 0 |

### acm-p2p-noti-creator-service-robot

| ชื่อที่ค้น | อ้างอิง | codemap | codemap --all | rg / grep | rg -i |
| --- | ---: | ---: | ---: | ---: | ---: |
| `validate the status should be NOK` | 2 | 2 | 2 | 2 | 2 |
| `Select All Notification Table By Header` | 12 | 12 | 12 | 12 | 12 |
| `TC_PNC_00004 fail - Consume the duplicated P2P transfer message from RabbitMQ (Idempotent)` | 0 | 0 | 0 | 0 | 0 |

### kym-file-operator-service-robot

| ชื่อที่ค้น | อ้างอิง | codemap | codemap --all | rg / grep | rg -i |
| --- | ---: | ---: | ---: | ---: | ---: |
| `EWC Database Connect` | 2 | 2 | 2 | 2 | 2 |
| `SAVE MERCHANT EDD - Verify Payload Value and Excel Cell` | 16 | 16 | 16 | 16 | 16 |
| `TC_KYM_FOS_00002 - Save Merchant EDD File - Success` | 0 | 0 | 0 | 0 | 0 |

### acm-merchant-api-robot-py3

| ชื่อที่ค้น | อ้างอิง | codemap | codemap --all | rg / grep | rg -i |
| --- | ---: | ---: | ---: | ---: | ---: |
| `Call update merchant risk level` | 39 | 39 | 39 | 39 | 39 |
| `Common - close mapi connection` | 122 | 40 | 122 | 35 | 122 |
| `TC_MAPI_01485 Success - Verify publish message "Update Profile-Type" to RabbitMQ when call update merchant risk level API` | 0 | 0 | 0 | 0 | 0 |

## ตรวจ .resource และไฟล์ผลรัน

หกโปรเจกต์มีเฉพาะไฟล์ `.robot` ในชุดสแกน จึงเพิ่ม fixture แยกที่มี `suite.robot` เรียก `Shared Cart Keyword` ซึ่งประกาศใน `shared.resource` ใส่ชื่อเดียวกันใน `log.html`, `report.html`, `output.xml` และไฟล์ `.robot` ใต้ `results/` ที่ถูก ignore ตัวอ่านอ้างอิงและทุกเครื่องมือเจอ **1 นิยามและ 1 ตำแหน่งเรียก** จากสองไฟล์ซอร์ส และเทสต์ discovery ตรวจการข้ามรายงานโดยตรง

ตรวจใน `acm-merchant-api-robot-py3` เพิ่มแล้วว่า Git ignore ครอบคลุม `log.html`, `report.html`, `output.xml` และภาพใต้ `results/` การ outline `output.xml` โดยตรงคืนสถานะ `generated_robot_output` และ trace ของ `Call update merchant risk level` ชี้ไปที่ `POST /acm-aplus-merchant-api/api/v1/merchants/risk-level`

คำถาม `Call update merchant risk level` เจอจุดเรียก 39/39 ทุกเครื่องมือ `rg` และ `grep` มีข้อความเพิ่ม 10 บรรทัด จากคอมเมนต์ เอกสาร และ keyword คนละชื่อที่ขึ้นต้นด้วย `[Suite setup]` ส่วน `rg -i` มีเพิ่มอีก 1 บรรทัดจากชื่อเทส `TC_MAPI_01485`

## ข้อจำกัด

ชุดนี้วัดชื่อเต็มและ static call sites ยังไม่วัดคำค้นสั้น การ resolve ชื่อ keyword ที่ได้จากตัวแปรขณะรัน หรือเวลาที่ใช้รัน suite จริง การทดสอบ Merchant ใช้การอ่านซอร์สเท่านั้น
