//! UTF-16 buffer shared synchronously with the browser. One instance per tab.
use std::cell::RefCell;
const CAP:usize=4096;
thread_local! {static BUF:RefCell<[u16;CAP]>=const {RefCell::new([0;CAP])};}
fn fold(raw:u16)->Option<u16>{
    if raw<128 {return Some((raw as u8).to_ascii_lowercase() as u16)}
    if (0x300..=0x36f).contains(&raw){return None}
    let Some(c)=char::from_u32(raw.into()) else {return Some(raw)};
    Some(match c {
        'a'|'à'|'á'|'ả'|'ã'|'ạ'|'ă'|'ằ'|'ắ'|'ẳ'|'ẵ'|'ặ'|'â'|'ầ'|'ấ'|'ẩ'|'ẫ'|'ậ'|'A'|'À'|'Á'|'Ả'|'Ã'|'Ạ'|'Ă'|'Ằ'|'Ắ'|'Ẳ'|'Ẵ'|'Ặ'|'Â'|'Ầ'|'Ấ'|'Ẩ'|'Ẫ'|'Ậ' => 'a',
        'e'|'è'|'é'|'ẻ'|'ẽ'|'ẹ'|'ê'|'ề'|'ế'|'ể'|'ễ'|'ệ'|'E'|'È'|'É'|'Ẻ'|'Ẽ'|'Ẹ'|'Ê'|'Ề'|'Ế'|'Ể'|'Ễ'|'Ệ' => 'e',
        'i'|'ì'|'í'|'ỉ'|'ĩ'|'ị'|'I'|'Ì'|'Í'|'Ỉ'|'Ĩ'|'Ị' => 'i',
        'o'|'ò'|'ó'|'ỏ'|'õ'|'ọ'|'ô'|'ồ'|'ố'|'ổ'|'ỗ'|'ộ'|'ơ'|'ờ'|'ớ'|'ở'|'ỡ'|'ợ'|'O'|'Ò'|'Ó'|'Ỏ'|'Õ'|'Ọ'|'Ô'|'Ồ'|'Ố'|'Ổ'|'Ỗ'|'Ộ'|'Ơ'|'Ờ'|'Ớ'|'Ở'|'Ỡ'|'Ợ' => 'o',
        'u'|'ù'|'ú'|'ủ'|'ũ'|'ụ'|'ư'|'ừ'|'ứ'|'ử'|'ữ'|'ự'|'U'|'Ù'|'Ú'|'Ủ'|'Ũ'|'Ụ'|'Ư'|'Ừ'|'Ứ'|'Ử'|'Ữ'|'Ự' => 'u',
        'y'|'ỳ'|'ý'|'ỷ'|'ỹ'|'ỵ'|'Y'|'Ỳ'|'Ý'|'Ỷ'|'Ỹ'|'Ỵ' => 'y',
        'd'|'đ'|'D'|'Đ' => 'd',
        other=>other
    } as u16)
}
#[no_mangle]
pub extern "C" fn buffer()->*mut u16 { BUF.with(|b|b.borrow_mut().as_mut_ptr()) }
#[no_mangle]
pub extern "C" fn normalize(size:usize)->usize{
    BUF.with(|b|{
        let mut buf=b.borrow_mut();
        let mut out=0;
        for i in 0..size.min(CAP) {
            if let Some(c)=fold(buf[i]){buf[out]=c;out+=1;}
        }
        out
    })
}
#[test]
fn vietnamese(){
    let s="Đặng Thị HƯƠNG 😊 A\u{301}";
    let result:Vec<_>=s.encode_utf16().filter_map(fold).collect();
    assert_eq!(String::from_utf16(&result).unwrap(),"dang thi huong 😊 a");
}
